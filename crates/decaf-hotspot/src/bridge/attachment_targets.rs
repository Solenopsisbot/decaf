//! Fabric data attachments held by server players (wave 1220, P11): the `AttachmentTarget`
//! members, and `AttachmentRegistry.create*`, which run a mod's lambdas.
//!
//! # Why a fast route
//!
//! Every member of Fabric's `AttachmentTarget` is a default method that the shim makes a
//! `Bridge.call` stub, so `player.getAttachedOrCreate(TYPE)` reaches the bridge with the
//! mod's `Supplier`, and `AttachmentRegistry.create(id, b -> ...)` with its `Consumer`. The host
//! model cannot run either: there is no trampoline from the model into Java
//! (docs/hotspot/bridge.md, "Callbacks"). So, as `Util.make` and `Optionull.mapOrDefault` do
//! (`mod.rs`, `Fast`), these routes are answered by the `call` native itself, with no bridge
//! state held while Java runs:
//!
//! * **`create*`** replays `AttachmentRegistry`'s own bytecode (fabric-api 0.168.0+26.3, data
//!   attachment 2.2.37): `builder()`, then the consumer, then `buildAndRegister(id)`, each the
//!   shim's own call, so each step goes through the builder model in `fabric_attachment.rs`
//!   exactly as a mod's explicit chain does. `createDefaulted`/`createPersistent` are the
//!   same with Fabric's one-line lambda (`initializer`/`persistent`), `create(id)` with its
//!   empty one.
//! * **Holder members** on a server player of a known life: the bridge admits the receiver
//!   (the running server's `ServerPlayer` for one `(uuid, session, life)`, the same object it
//!   crossed as) and the type (a verified type carrier whose registration installed its
//!   snapshot), then `decaf.rt.Attachments.call` runs the member as Fabric's defaults and
//!   `AttachmentTargetsMixin` run it, on that life's own `IdentityHashMap`. Every other
//!   receiver or type is handed back to the route, which counts it as before.
//!
//! # One store per life
//!
//! Vanilla makes a new `ServerPlayer` at every login and every respawn, and Fabric's map is a
//! field of that object, so a life's store is keyed by `(uuid, session, life)`, exactly the
//! objects the bridge keeps apart (`State::player_pins`). Fabric moves values between lives
//! itself: `AttachmentEntrypoint` runs `AttachmentTargetImpl.transfer(old, new, !alive)` at
//! `ServerPlayerEvents.AFTER_RESPAWN`, by reference, keeping only `copyOnDeath` types after a
//! death. HotSpot dispatches no player event, so the embedder hands the clone over
//! ([`player_cloned`], `embed::ServerBoundary::PlayerCloned`) and the transfer runs there. A
//! life the game no longer holds (respawned away from, logged out, removed at a stop) is
//! *retired*: a mod that kept the old object still reads its values, as in Java, but it is no
//! longer saved. Every store goes with the server ([`State::drop_attachment_lives`]): a later
//! world reuses the same keys.
//!
//! # What is counted
//!
//! Each under `bridge: <tag>` in the session's host (`StdHost::note_unknown_game_hook`):
//!
//! * [`SYNC_NOT_SENT`]: a `setAttached` that changed a synced type's value, where Fabric builds
//!   an `AttachmentChange` (encoding the value with the type's stream codec) and sends it to
//!   the player and those tracking it. Nothing is sent to a client on HotSpot.
//! * [`SAVE_NOT_RUN`]: a persistent type holding a value on a life when the game saves that
//!   player for good: the logout, or the server's `removeAll` at a stop. Fabric's
//!   `EntityMixin` writes each such value through the type's codec into the player's data; the
//!   codec would run on the JVM against `NbtOps`, which is a model shim here, so nothing is
//!   saved and the next session starts without the value. Counted at the save point it
//!   matters for, never silently dropped.
//! * [`SAVE_NO_BOUNDARY`]: a persistent type's first value on a life (once per type and life,
//!   a transfer's sets included, since Fabric saves the new `ServerPlayer`). From then on Fabric
//!   writes it at every save of that player: `PlayerList#saveAll` on the autosave interval,
//!   `/save-all`, a logout, the stop. HotSpot hears only the last two, so a crash or a backup
//!   after a save it did not hear would otherwise diverge from Fabric's world uncounted (wave
//!   1220 P11 review, P1-2). The logout and stop keep their own [`SAVE_NOT_RUN`] counts.
//! * [`LOAD_NOT_RUN`]: the first call touching a persistent type on a login life (life 0 of a
//!   session). At a login Fabric's `EntityMixin` reads `fabric:attachments` from the player's
//!   saved data through each type's codec; Sunrise exposes no such read here, so the login's
//!   store starts empty, and an input world that holds saved values would be answered without
//!   them (review P1-1). Non-persistent types are exact: Fabric loads only persistent ones. A
//!   respawn's life loads nothing in Fabric either (the transfer moves the values).
//! * [`LISTENERS_NOT_RUN`]: a set on a type whose `onAttachedSet` event a mod asked this life
//!   for. The request itself stays the counted host call it was.

use super::fabric_attachment::PERSISTENT;
use super::{
    Fail, HostKind, JNIEnv, JObject, JObjectArray, JValue, RouteKind, Routes, SERVER_PLAYER, State,
    Value, native_failure, player_key_life, retrying,
};
use jni::objects::{GlobalRef, JIntArray, WeakRef};
use jni::sys::jobject;
use std::collections::BTreeMap;

const REGISTRY: &str = "net/fabricmc/fabric/api/attachment/v1/AttachmentRegistry";
const TARGET: &str = "net/fabricmc/fabric/api/attachment/v1/AttachmentTarget";
const RUNTIME: &str = "decaf/rt/Attachments";
const RUNTIME_TARGET: &str = "Ldecaf/rt/Attachments$Target;";
const BUILDER_DESC: &str = "Lnet/fabricmc/fabric/api/attachment/v1/AttachmentRegistry$Builder;";
const TYPE_DESC: &str = "Lnet/fabricmc/fabric/api/attachment/v1/AttachmentType;";

/// A changed synced value Fabric would send.
pub(super) const SYNC_NOT_SENT: &str = "fabric attachment sync (not sent)";
/// A persistent value the game would save at a logout or a stop.
pub(super) const SAVE_NOT_RUN: &str = "fabric attachment save (codec not run)";
/// A persistent type's first value on a life: a save owed at points HotSpot does not hear.
pub(super) const SAVE_NO_BOUNDARY: &str = "fabric attachment save (no save boundary)";
/// A login life's first persistent access: the saved values Fabric would have read.
pub(super) const LOAD_NOT_RUN: &str = "fabric attachment load (codec not run)";
/// A set whose `onAttachedSet` listeners Fabric would run.
pub(super) const LISTENERS_NOT_RUN: &str = "fabric attachment onAttachedSet listeners (not run)";

/// One fast attachment route ([`fast_rows`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FastAttachment {
    Create(Create),
    Holder(TargetOp),
}

/// Which `AttachmentRegistry` static: all four are `create(id, consumer)` in the bytecode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Create {
    /// `create(Identifier, Consumer)` @0-18.
    Consumer,
    /// `create(Identifier)`: an empty consumer.
    Plain,
    /// `createDefaulted(Identifier, Supplier)`: `builder.initializer(supplier)`.
    Defaulted,
    /// `createPersistent(Identifier, Codec)`: `builder.persistent(codec)`.
    Persistent,
}

/// One `AttachmentTarget` member, numbered as `decaf.rt.Attachments` numbers them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TargetOp {
    Get = 0,
    GetOrThrow = 1,
    GetOrSet = 2,
    GetOrCreate = 3,
    /// The one-argument `getAttachedOrCreate(type)`, with the type's own initializer.
    GetOrCreateDefault = 4,
    GetOrElse = 5,
    GetOrGet = 6,
    Set = 7,
    Has = 8,
    Remove = 9,
    Modify = 10,
    /// Marks the life, then goes to the route, which counts the request.
    OnAttachedSet = 11,
}

impl TargetOp {
    fn arity(self) -> usize {
        match self {
            Self::GetOrSet | Self::GetOrCreate | Self::GetOrElse | Self::GetOrGet => 2,
            Self::Set | Self::Modify => 2,
            _ => 1,
        }
    }

    /// The interface the second argument is declared as, when it is a lambda the member calls.
    fn callback(self) -> Option<&'static str> {
        match self {
            Self::GetOrCreate | Self::GetOrGet => Some("java/util/function/Supplier"),
            Self::Modify => Some("java/util/function/UnaryOperator"),
            _ => None,
        }
    }
}

const CREATES: &[(&str, &str, Create)] = &[
    (
        "create",
        "(Lnet/minecraft/resources/Identifier;Ljava/util/function/Consumer;)Lnet/fabricmc/fabric/api/attachment/v1/AttachmentType;",
        Create::Consumer,
    ),
    (
        "create",
        "(Lnet/minecraft/resources/Identifier;)Lnet/fabricmc/fabric/api/attachment/v1/AttachmentType;",
        Create::Plain,
    ),
    (
        "createDefaulted",
        "(Lnet/minecraft/resources/Identifier;Ljava/util/function/Supplier;)Lnet/fabricmc/fabric/api/attachment/v1/AttachmentType;",
        Create::Defaulted,
    ),
    (
        "createPersistent",
        "(Lnet/minecraft/resources/Identifier;Lcom/mojang/serialization/Codec;)Lnet/fabricmc/fabric/api/attachment/v1/AttachmentType;",
        Create::Persistent,
    ),
];

const OBJ_OF_TYPE: &str =
    "(Lnet/fabricmc/fabric/api/attachment/v1/AttachmentType;)Ljava/lang/Object;";
const OBJ_OF_TYPE_OBJ: &str =
    "(Lnet/fabricmc/fabric/api/attachment/v1/AttachmentType;Ljava/lang/Object;)Ljava/lang/Object;";
const OBJ_OF_TYPE_SUPPLIER: &str = "(Lnet/fabricmc/fabric/api/attachment/v1/AttachmentType;Ljava/util/function/Supplier;)Ljava/lang/Object;";

const MEMBERS: &[(&str, &str, TargetOp)] = &[
    ("getAttached", OBJ_OF_TYPE, TargetOp::Get),
    ("getAttachedOrThrow", OBJ_OF_TYPE, TargetOp::GetOrThrow),
    ("getAttachedOrSet", OBJ_OF_TYPE_OBJ, TargetOp::GetOrSet),
    (
        "getAttachedOrCreate",
        OBJ_OF_TYPE_SUPPLIER,
        TargetOp::GetOrCreate,
    ),
    (
        "getAttachedOrCreate",
        OBJ_OF_TYPE,
        TargetOp::GetOrCreateDefault,
    ),
    ("getAttachedOrElse", OBJ_OF_TYPE_OBJ, TargetOp::GetOrElse),
    ("getAttachedOrGet", OBJ_OF_TYPE_SUPPLIER, TargetOp::GetOrGet),
    ("setAttached", OBJ_OF_TYPE_OBJ, TargetOp::Set),
    (
        "hasAttached",
        "(Lnet/fabricmc/fabric/api/attachment/v1/AttachmentType;)Z",
        TargetOp::Has,
    ),
    ("removeAttached", OBJ_OF_TYPE, TargetOp::Remove),
    (
        "modifyAttached",
        "(Lnet/fabricmc/fabric/api/attachment/v1/AttachmentType;Ljava/util/function/UnaryOperator;)Ljava/lang/Object;",
        TargetOp::Modify,
    ),
    (
        "onAttachedSet",
        "(Lnet/fabricmc/fabric/api/attachment/v1/AttachmentType;)Lnet/fabricmc/fabric/api/event/Event;",
        TargetOp::OnAttachedSet,
    ),
];

/// The declared rows of [`CREATES`] (static) and [`MEMBERS`] (virtual) in `routes`. An alias a
/// subclass links (`Player#getAttachedOrCreate`, carryon's own `invokevirtual`) inherits its
/// declaration's fast route (`mod.rs`, `alias`).
pub(super) fn fast_rows(routes: &Routes) -> Vec<(i32, FastAttachment)> {
    let kind_is = |id: i32, kind: RouteKind| routes.get(id).is_some_and(|r| r.kind == kind);
    let creates = CREATES.iter().filter_map(|&(name, desc, which)| {
        routes
            .declared(REGISTRY, name, desc)
            .filter(|&id| kind_is(id, RouteKind::Static))
            .map(|id| (id, FastAttachment::Create(which)))
    });
    let members = MEMBERS.iter().filter_map(|&(name, desc, op)| {
        routes
            .declared(TARGET, name, desc)
            .filter(|&id| kind_is(id, RouteKind::Virtual))
            .map(|id| (id, FastAttachment::Holder(op)))
    });
    creates.chain(members).collect()
}

/// What [`fast`] did with a call.
#[derive(Clone, Copy)]
pub(super) enum FastAnswer {
    /// Answered here: the result (null for `void`), or null with an exception pending.
    Answered(jobject),
    /// Not one this answers: the route takes it, as before this package.
    HandBack,
}

/// Answer one fast attachment route (see the module docs), on the calling thread, with the
/// state borrowed only to admit the call and to count what it did.
pub(super) fn fast<'l>(
    env: &mut JNIEnv<'l>,
    id: i32,
    op: FastAttachment,
    recv: &JObject<'l>,
    args: &JObjectArray<'l>,
) -> FastAnswer {
    decaf_hotspot::native::boundary(env, FastAnswer::Answered(std::ptr::null_mut()), |env| {
        let run = match op {
            FastAttachment::Create(which) => create(env, which, recv, args),
            FastAttachment::Holder(op) => holder(env, op, recv, args),
        };
        match run {
            Ok(Some(answer)) => FastAnswer::Answered(answer),
            Ok(None) => FastAnswer::HandBack,
            // A Java exception (the mod's lambda, Fabric's own throw, or a nested call's
            // refusal) is the member's: it propagates unchanged.
            Err(_) if env.exception_check().unwrap_or(false) => {
                FastAnswer::Answered(std::ptr::null_mut())
            }
            Err(fail) => {
                native_failure(env, fail, |s| s.member_text(id));
                FastAnswer::Answered(std::ptr::null_mut())
            }
        }
    })
}

/// The call's arguments, snapshot once, or `None` when there are not `n`.
fn operands<'l>(
    env: &mut JNIEnv<'l>,
    args: &JObjectArray<'l>,
    n: usize,
) -> Result<Option<Vec<JObject<'l>>>, Fail> {
    if args.is_null() || env.get_array_length(args)? as usize != n {
        return Ok(None);
    }
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        out.push(env.get_object_array_element(args, i as i32)?);
    }
    Ok(Some(out))
}

/// `AttachmentRegistry.create(id, consumer)` @0-18 and the three statics that call it.
fn create<'l>(
    env: &mut JNIEnv<'l>,
    which: Create,
    recv: &JObject<'l>,
    args: &JObjectArray<'l>,
) -> Result<Option<jobject>, Fail> {
    let n = if which == Create::Plain { 1 } else { 2 };
    if !recv.is_null() {
        return Ok(None);
    }
    let Some(operands) = operands(env, args, n)? else {
        return Ok(None);
    };
    let admitted = retrying(env, |state, _| {
        state.ensure_models_bound()?;
        Ok(state.fabric_attachment_surface())
    })?;
    if !admitted {
        return Ok(None);
    }
    // `AttachmentRegistryImpl.builder()`, which `AttachmentRegistry.builder()` also is.
    let builder = env
        .call_static_method(REGISTRY, "builder", format!("(){BUILDER_DESC}"), &[])?
        .l()?;
    if builder.is_null() {
        return Err(Fail::Refuse(
            "AttachmentRegistry.builder() answered null".into(),
        ));
    }
    match which {
        Create::Consumer => {
            let consumer = &operands[1];
            if consumer.is_null() {
                // `aload_1; aload_2; invokeinterface Consumer.accept` with the local table
                // the jar has: the JVM's helpful message names `consumer`.
                env.throw_new(
                    "java/lang/NullPointerException",
                    "Cannot invoke \"java.util.function.Consumer.accept(Object)\" because \"consumer\" is null",
                )?;
                return Ok(Some(std::ptr::null_mut()));
            }
            env.call_method(
                consumer,
                "accept",
                "(Ljava/lang/Object;)V",
                &[JValue::Object(&builder)],
            )?;
        }
        Create::Plain => {}
        Create::Defaulted => {
            env.call_method(
                &builder,
                "initializer",
                format!("(Ljava/util/function/Supplier;){BUILDER_DESC}"),
                &[JValue::Object(&operands[1])],
            )?;
        }
        Create::Persistent => {
            env.call_method(
                &builder,
                "persistent",
                format!("(Lcom/mojang/serialization/Codec;){BUILDER_DESC}"),
                &[JValue::Object(&operands[1])],
            )?;
        }
    }
    let built = env
        .call_method(
            &builder,
            "buildAndRegister",
            format!("(Lnet/minecraft/resources/Identifier;){TYPE_DESC}"),
            &[JValue::Object(&operands[0])],
        )?
        .l()?;
    Ok(Some(built.into_raw()))
}

/// What [`State::admit_holder`] found for one holder call.
struct Admitted<'l> {
    session: u64,
    life: Life,
    target: JObject<'l>,
    flags: i32,
    initializer: JObject<'l>,
}

/// One `AttachmentTarget` member on a server player life (see the module docs).
fn holder<'l>(
    env: &mut JNIEnv<'l>,
    op: TargetOp,
    recv: &JObject<'l>,
    args: &JObjectArray<'l>,
) -> Result<Option<jobject>, Fail> {
    if recv.is_null() {
        return Ok(None);
    }
    let Some(operands) = operands(env, args, op.arity())? else {
        return Ok(None);
    };
    let ty = &operands[0];
    let arg = operands.get(1);
    let admitted = retrying(env, |state, env| state.admit_holder(env, recv, ty, op, arg))?;
    let Some(Admitted {
        session,
        life,
        target,
        flags,
        initializer,
    }) = admitted
    else {
        return Ok(None);
    };
    if op == TargetOp::OnAttachedSet {
        env.call_static_method(
            RUNTIME,
            "listen",
            format!("({RUNTIME_TARGET}Ljava/lang/Object;)V"),
            &[JValue::Object(&target), JValue::Object(ty)],
        )?;
        return Ok(None);
    }
    let null = JObject::null();
    let second = match op {
        TargetOp::GetOrCreateDefault => &initializer,
        _ => arg.unwrap_or(&null),
    };
    let answer = env.call_static_method(
        RUNTIME,
        "call",
        format!("({RUNTIME_TARGET}ILjava/lang/Object;ILjava/lang/Object;)Ljava/lang/Object;"),
        &[
            JValue::Object(&target),
            JValue::Int(op as i32),
            JValue::Object(ty),
            JValue::Int(flags),
            JValue::Object(second),
        ],
    );
    // What the member did is counted even when it threw (in `setAttached` a mod's `equals`
    // runs after the put): take the exception aside while counting, then throw it again.
    let thrown = if env.exception_check()? {
        let thrown = env.exception_occurred()?;
        env.exception_clear()?;
        Some(thrown)
    } else {
        None
    };
    drain(env, session, life, &target)?;
    if let Some(thrown) = thrown {
        env.throw(thrown)?;
        return Ok(Some(std::ptr::null_mut()));
    }
    Ok(Some(answer?.l()?.into_raw()))
}

/// Count what the last call on `target` did ([`SYNC_NOT_SENT`], [`LISTENERS_NOT_RUN`],
/// [`SAVE_NO_BOUNDARY`]) and keep how many persistent values it holds now, for the save points.
fn drain(env: &mut JNIEnv, session: u64, life: Life, target: &JObject) -> Result<(), Fail> {
    let counts = env
        .call_static_method(
            RUNTIME,
            "drain",
            format!("({RUNTIME_TARGET})[I"),
            &[JValue::Object(target)],
        )?
        .l()?;
    let mut read = [0i32; 4];
    env.get_int_array_region(JIntArray::from(counts), 0, &mut read)?;
    let [syncs, unheard, unsaved, owed] = read.map(|n| usize::try_from(n).unwrap_or(0));
    retrying(env, |state, _| {
        if state.session_id != session {
            return Err(Fail::Refuse("an attachment call crossed sessions".into()));
        }
        let host = state.backend.host();
        for _ in 0..syncs {
            host.note_unknown_game_hook(SYNC_NOT_SENT);
        }
        for _ in 0..unheard {
            host.note_unknown_game_hook(LISTENERS_NOT_RUN);
        }
        for _ in 0..owed {
            host.note_unknown_game_hook(SAVE_NO_BOUNDARY);
        }
        if let Some(store) = state.attachment_lives.lives.get_mut(&life) {
            store.unsaved = unsaved;
        }
        Ok(())
    })
}

/// A player life: `(uuid, (session, life))`, as `player_key_life` reads a player's key.
type Life = (u128, (u32, u32));

/// One life's store.
struct LifeStore {
    /// The life's `decaf.rt.Attachments$Target`.
    target: GlobalRef,
    /// The life's `ServerPlayer`, once a holder call crossed it (a store a respawn made comes
    /// before its object does): a retired store goes once Java collected it.
    player: Option<WeakRef>,
    /// The persistent values it held after its last call ([`SAVE_NOT_RUN`]).
    unsaved: usize,
    /// The game no longer holds this life: it was saved (and counted) when it was retired.
    retired: bool,
    /// A login life's load was counted ([`LOAD_NOT_RUN`]).
    load_counted: bool,
}

/// Every life's store this server made ([`State::attachment_lives`]).
#[derive(Default)]
pub(super) struct Lives {
    lives: BTreeMap<Life, LifeStore>,
}

impl State {
    /// Admit one holder call: the receiver is the running server's `ServerPlayer` of a known
    /// life, crossed as exactly this object; the type a verified, registered type carrier; a
    /// lambda argument the interface it is declared as. Anything else goes to the route.
    fn admit_holder<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        recv: &JObject,
        ty: &JObject,
        op: TargetOp,
        arg: Option<&JObject>,
    ) -> Result<Option<Admitted<'l>>, Fail> {
        self.ensure_models_bound()?;
        if !self.fabric_attachment_surface() || self.server_stopped {
            return Ok(None);
        }
        let Some(life) = self.player_life_of(env, recv)? else {
            return Ok(None);
        };
        let Some((flags, initializer)) = self.attachment_type_for_holder(env, ty)? else {
            return Ok(None);
        };
        if let (Some(class), Some(arg)) = (op.callback(), arg)
            && !arg.is_null()
            && !self.is_instance_of(env, arg, class)?
        {
            return Ok(None);
        }
        let target = self.life_target(env, life, Some(recv))?;
        // A login life (the mod's `next_life` starts each session at life 0) that a persistent
        // type is first read or written on: the load Fabric would have done ([`LOAD_NOT_RUN`]).
        // `onAttachedSet` reads no value, so it does not count it.
        if life.1.1 == 0
            && flags & PERSISTENT != 0
            && op != TargetOp::OnAttachedSet
            && let Some(store) = self.attachment_lives.lives.get_mut(&life)
            && !store.load_counted
        {
            store.load_counted = true;
            self.backend.host().note_unknown_game_hook(LOAD_NOT_RUN);
        }
        Ok(Some(Admitted {
            session: self.session_id,
            life,
            target,
            flags,
            initializer,
        }))
    }

    /// The life `recv` is, when it is a `ServerPlayer` the bridge crossed for a known
    /// `(uuid, session, life)` and is that very object (`exact_game_class`: a player of a
    /// known life crosses as `ServerPlayer` itself).
    fn player_life_of(&mut self, env: &mut JNIEnv, recv: &JObject) -> Result<Option<Life>, Fail> {
        let value = self.decode_value(env, recv, "Ljava/lang/Object;")?;
        let Value::Host(handle) = &value else {
            return Ok(None);
        };
        if handle.kind() != HostKind::GameEntity
            || !handle.canonical()
            || self.exact_game_class(handle) != Some(SERVER_PLAYER)
        {
            return Ok(None);
        }
        let Some(life) = player_key_life(handle.key()) else {
            return Ok(None);
        };
        let Some(id) = self.handles.id(&value) else {
            return Ok(None);
        };
        if self.handles.java_origin(id) {
            return Ok(None);
        }
        let linked = self.object_for(env, id)?;
        if !env.is_same_object(&linked, recv)? {
            return Ok(None);
        }
        Ok(Some(life))
    }

    /// `life`'s store, made empty on first use (the mixin's map starts null); its player's
    /// object noted when known. Retired stores whose player Java collected are swept first.
    fn life_target<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        life: Life,
        player: Option<&JObject>,
    ) -> Result<JObject<'l>, Fail> {
        if !self.attachment_lives.lives.contains_key(&life) {
            let mut gone = Vec::new();
            for (key, store) in &self.attachment_lives.lives {
                if store.retired
                    && let Some(weak) = &store.player
                    && weak.is_garbage_collected(env)?
                {
                    gone.push(*key);
                }
            }
            for key in gone {
                self.attachment_lives.lives.remove(&key);
            }
            let target = env
                .call_static_method(RUNTIME, "target", format!("(){RUNTIME_TARGET}"), &[])?
                .l()?;
            let target = env.new_global_ref(target)?;
            self.attachment_lives.lives.insert(
                life,
                LifeStore {
                    target,
                    player: None,
                    unsaved: 0,
                    retired: false,
                    load_counted: false,
                },
            );
        }
        let store = self
            .attachment_lives
            .lives
            .get_mut(&life)
            .expect("inserted above");
        if store.player.is_none()
            && let Some(player) = player
        {
            store.player = env.new_weak_ref(player)?;
        }
        Ok(env.new_local_ref(store.target.as_obj())?)
    }

    /// Retire `life`, counting its persistent values ([`SAVE_NOT_RUN`]) when `saved`: the game
    /// saves the player it drops at a logout or a stop, not one it drops at a respawn.
    fn retire_life(&mut self, life: Life, saved: bool) {
        let Some(store) = self.attachment_lives.lives.get_mut(&life) else {
            return;
        };
        if store.retired {
            return;
        }
        store.retired = true;
        let unsaved = if saved { store.unsaved } else { 0 };
        let host = self.backend.host();
        for _ in 0..unsaved {
            host.note_unknown_game_hook(SAVE_NOT_RUN);
        }
    }

    /// The player `uuid` left (`State::player_left`): `PlayerList#remove` saves their current
    /// `ServerPlayer`, so its persistent values are counted, and each of their lives retires.
    pub(super) fn attachments_player_left(&mut self, uuid: u128) {
        let mine: Vec<Life> = self
            .attachment_lives
            .lives
            .keys()
            .filter(|(owner, _)| *owner == uuid)
            .copied()
            .collect();
        // The newest life is the one the server held; any older one was a respawn's, retired
        // then (unless its clone was never handed over, which the mod counts itself).
        let newest = mine.iter().max().copied();
        for life in mine {
            self.retire_life(life, Some(life) == newest);
        }
    }

    /// The server is stopping (`embed::ServerBoundary::BeforeStopped`): `MinecraftServer
    /// #stopServer` saves and removes every player (`PlayerList#removeAll`) before
    /// `SERVER_STOPPED`. Every life still held is counted and retired.
    pub fn attachments_server_stopping(&mut self) {
        let mut uuids: Vec<u128> = self
            .attachment_lives
            .lives
            .iter()
            .filter(|(_, store)| !store.retired)
            .map(|((uuid, _), _)| *uuid)
            .collect();
        uuids.dedup();
        for uuid in uuids {
            self.attachments_player_left(uuid);
        }
    }

    /// The server's state goes (`State::release_server_models`, a second start): a life still
    /// held is saved by the stop this missed, so it is counted, and every store goes, since the
    /// next world reuses the keys.
    pub(super) fn drop_attachment_lives(&mut self) {
        self.attachments_server_stopping();
        self.attachment_lives.lives.clear();
    }
}

/// **Hand-off (P11).** The player `uuid` was cloned into a new `ServerPlayer`
/// (`PlayerList#respawn`: a death, or the End exit with `death = false`), from life `from` to
/// life `to` (`(session, life)`, as the façade counts them). Runs Fabric's
/// `AttachmentTargetImpl.transfer(old, new, death)` on the two lives' stores, as
/// `AttachmentEntrypoint` does at `AFTER_RESPAWN`: every value of the old life by reference,
/// only `copyOnDeath` types after a death. The old life retires unsaved (the game does not
/// save the object it drops at a respawn). Nothing to do when the old life never held a store.
///
/// The embedder calls this once per clone, before any later HotSpot listener runs
/// (`embed::ServerBoundary::PlayerCloned`); no HotSpot listener runs between the clone and
/// `AFTER_RESPAWN`, since HotSpot dispatches no player event.
pub fn player_cloned(
    env: &mut JNIEnv,
    uuid: u128,
    from: (u32, u32),
    to: (u32, u32),
    death: bool,
) -> Result<(), String> {
    let lives = retrying(env, |state, env| {
        let (old, new) = ((uuid, from), (uuid, to));
        // A clone handed over twice (or a new life that already has a store) transfers once:
        // a second run would re-count the sets' listeners and syncs (review P3-2).
        if old == new
            || !state.attachment_lives.lives.contains_key(&old)
            || state.attachment_lives.lives.contains_key(&new)
        {
            return Ok(None);
        }
        state.retire_life(old, false);
        let original = env.new_local_ref(state.attachment_lives.lives[&old].target.as_obj())?;
        let target = state.life_target(env, new, None)?;
        Ok(Some((state.session_id, new, original, target)))
    })
    .map_err(|fail| format!("attachment transfer: {fail:?}"))?;
    let Some((session, new, original, target)) = lives else {
        return Ok(());
    };
    let moved = env.call_static_method(
        RUNTIME,
        "transfer",
        format!("({RUNTIME_TARGET}{RUNTIME_TARGET}Z)V"),
        &[
            JValue::Object(&original),
            JValue::Object(&target),
            JValue::Bool(death.into()),
        ],
    );
    if moved.is_err() {
        // A mod's `equals` threw inside a set. Fabric's transfer throws out of the respawn
        // there; here the respawn already happened, so it is counted and the rest stays.
        if env.exception_check().unwrap_or(false) {
            let _ = env.exception_clear();
        }
        let _ = retrying(env, |state, _| {
            state
                .backend
                .host()
                .note_unknown_game_hook("fabric attachment transfer threw");
            Ok(())
        });
    }
    drain(env, session, new, &target).map_err(|fail| format!("attachment transfer: {fail:?}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every member of the pinned `AttachmentTarget` and every `create*` static has a row,
    /// and the op numbers are the ones `decaf.rt.Attachments` switches on.
    #[test]
    fn rows_name_every_member_and_numbers_match_the_runtime() {
        let names: Vec<&str> = MEMBERS.iter().map(|(name, _, _)| *name).collect();
        for name in [
            "getAttached",
            "getAttachedOrThrow",
            "getAttachedOrSet",
            "getAttachedOrCreate",
            "getAttachedOrElse",
            "getAttachedOrGet",
            "setAttached",
            "hasAttached",
            "removeAttached",
            "onAttachedSet",
            "modifyAttached",
        ] {
            assert!(names.contains(&name), "{name}");
        }
        assert_eq!(MEMBERS.len(), 12, "getAttachedOrCreate has two overloads");
        let source = include_str!("../../java/decaf/rt/Attachments.java");
        for (constant, op) in [
            ("GET", TargetOp::Get),
            ("GET_OR_THROW", TargetOp::GetOrThrow),
            ("GET_OR_SET", TargetOp::GetOrSet),
            ("GET_OR_CREATE", TargetOp::GetOrCreate),
            ("GET_OR_CREATE_DEFAULT", TargetOp::GetOrCreateDefault),
            ("GET_OR_ELSE", TargetOp::GetOrElse),
            ("GET_OR_GET", TargetOp::GetOrGet),
            ("SET", TargetOp::Set),
            ("HAS", TargetOp::Has),
            ("REMOVE", TargetOp::Remove),
            ("MODIFY", TargetOp::Modify),
        ] {
            let line = format!("static final int {constant} = {};", op as i32);
            assert!(source.contains(&line), "{line}");
        }
        for (constant, bit) in [
            (
                "COPY_ON_DEATH",
                super::super::fabric_attachment::COPY_ON_DEATH,
            ),
            ("SYNCED", super::super::fabric_attachment::SYNCED),
            ("PERSISTENT", super::super::fabric_attachment::PERSISTENT),
        ] {
            let line = format!("public static final int {constant} = {bit};");
            assert!(source.contains(&line), "{line}");
        }
        assert_eq!(CREATES.len(), 4);
    }
}

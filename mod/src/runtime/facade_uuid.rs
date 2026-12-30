//! Whether a server player's UUID is still the one the façade gives (`Entity.getUUID()` and
//! `Entity.getStringUUID()`), for the player objects of a firing and for a clone's old player.
//!
//! In the 26.3 client bytecode, Player.<init> and readAdditionalSaveData call setUUID
//! with gameProfile.id(). Entity.load delegates to readAdditionalSaveData. The getters
//! read Entity.uuid and Entity.stringUUID, both written by setUUID.
//!
//! **What refuses.** Decaf weaves no Mixin into a game class, so on `ServerPlayer` and each class
//! above it no selected Mixin, nor a super-Mixin of one, may:
//!
//! - have code in, or in place of, `getUUID`, `getStringUUID` or `setUUID`;
//! - store either field, or give it a setter;
//! - call `setUUID` on its own target or through one of the player's classes;
//! - change a value on its way through `ServerPlayer`'s or `Player`'s constructor that could be
//!   the profile or the id, or anything on its way through `load`.
//!
//! A selection that is pending, incomplete or late refuses, as for every other façade read.
//!
//! **What does not.** An unrelated injector into a constructor, such as Nerb's around
//! `new ServerRecipeBook`, cannot reach the profile: its handler is given and returns other types.
//! A cut walk cannot exclude a call to the public setUUID, even in a helper that
//! cannot directly store either protected field. Keep both answers closed in that case.
//! This gate inspects the selected Mixins. It does not model arbitrary reflective
//! writes or changes performed by ordinary mod code.

use crate::runtime::facade_stance::RECEIVERS;
use crate::runtime::game_mixin_gate::{
    SelectedMixin, descriptor_params, descriptor_return, descriptor_returns_void, may_run_in,
};
use crate::runtime::mixin_handlers::{MemberSummary, Owner, Role};
use crate::runtime::{GameMixins, StdHost};

const SERVER_PLAYER: &str = RECEIVERS[0];
const PLAYER: &str = RECEIVERS[1];
#[cfg(test)]
const ENTITY: &str = RECEIVERS[4];
const GAME_PROFILE: &str = "com/mojang/authlib/GameProfile";
const PLAYER_LIST: &str = "net/minecraft/server/players/PlayerList";
const LOGIN_LISTENER: &str = "net/minecraft/server/network/ServerLoginPacketListenerImpl";
const GET: (&str, &str) = ("getUUID", "()Ljava/util/UUID;");
const GET_TEXT: (&str, &str) = ("getStringUUID", "()Ljava/lang/String;");
const SET: (&str, &str) = ("setUUID", "(Ljava/util/UUID;)V");
const LOAD: (&str, &str) = ("load", "(Lnet/minecraft/world/level/storage/ValueInput;)V");
const READ_SAVE: (&str, &str) = (
    "readAdditionalSaveData",
    "(Lnet/minecraft/world/level/storage/ValueInput;)V",
);
const RESTORE_ENTITY: (&str, &str) = ("restoreFrom", "(Lnet/minecraft/world/entity/Entity;)V");
const RESTORE_PLAYER: (&str, &str) = (
    "restoreFrom",
    "(Lnet/minecraft/server/level/ServerPlayer;Z)V",
);
const FIELDS: [(&str, &str); 2] = [
    ("uuid", "Ljava/util/UUID;"),
    ("stringUUID", "Ljava/lang/String;"),
];
const SERVER_PLAYER_CTOR: &str = "(Lnet/minecraft/server/MinecraftServer;Lnet/minecraft/server/level/ServerLevel;Lcom/mojang/authlib/GameProfile;Lnet/minecraft/server/level/ClientInformation;)V";
const PLAYER_CTOR: &str = "(Lnet/minecraft/world/level/Level;Lcom/mojang/authlib/GameProfile;)V";

/// Game methods checked by [`StdHost::player_uuid_kept`] (verified against 26.3 bytecode).
#[cfg(test)]
pub(crate) const GATE_METHODS: &[(&str, &str, &str)] = &[
    (ENTITY, GET.0, GET.1),
    (ENTITY, GET_TEXT.0, GET_TEXT.1),
    (ENTITY, SET.0, SET.1),
    (ENTITY, LOAD.0, LOAD.1),
    (ENTITY, READ_SAVE.0, READ_SAVE.1),
    (ENTITY, RESTORE_ENTITY.0, RESTORE_ENTITY.1),
    (PLAYER, "<init>", PLAYER_CTOR),
    (PLAYER, READ_SAVE.0, READ_SAVE.1),
    (SERVER_PLAYER, "<init>", SERVER_PLAYER_CTOR),
    (SERVER_PLAYER, READ_SAVE.0, READ_SAVE.1),
    (SERVER_PLAYER, RESTORE_PLAYER.0, RESTORE_PLAYER.1),
];

/// Game fields checked by [`StdHost::player_uuid_kept`] (verified against 26.3 bytecode).
#[cfg(test)]
pub(crate) const GATE_FIELDS: &[(&str, &str, &str)] = &[
    (ENTITY, FIELDS[0].0, FIELDS[0].1),
    (ENTITY, FIELDS[1].0, FIELDS[1].1),
];

/// MixinExtras' references to a target method's locals, which a handler may write.
const LOCAL_REFS: &str = "Lcom/llamalad7/mixinextras/sugar/ref/";
/// The types under which a handler can be given, or return, a profile or an id: their own, what
/// `@Coerce` may widen them to, and `@ModifyArgs`' bundle.
const IDENTITY_TYPES: [&str; 8] = [
    "Lcom/mojang/authlib/GameProfile;",
    "Ljava/util/UUID;",
    "Ljava/lang/Object;",
    "Ljava/lang/Record;",
    "Ljava/lang/Comparable;",
    "Ljava/io/Serializable;",
    "Lorg/spongepowered/asm/mixin/injection/invoke/arg/Args;",
    LOCAL_REFS,
];

fn type_touches_identity(ty: &str) -> bool {
    let base = ty.trim_start_matches('[');
    IDENTITY_TYPES
        .iter()
        .any(|kind| base == *kind || base.starts_with(kind))
}

fn descriptor_touches_identity(descriptor: &str) -> bool {
    let Some(params) = descriptor_params(descriptor) else {
        return true;
    };
    let Some(ret) = descriptor_return(descriptor) else {
        return true;
    };
    params.iter().any(|p| type_touches_identity(p)) || type_touches_identity(ret)
}

/// A handler that only runs beside the target's code: it neither skips any nor writes a local.
fn runs_beside(member: &MemberSummary) -> bool {
    let Some(params) = descriptor_params(&member.descriptor) else {
        return false;
    };
    matches!(&member.role, Role::Injector(kind) if kind == "Inject")
        && !member.cancellable
        && !params
            .iter()
            .any(|p| p.trim_start_matches('[').starts_with(LOCAL_REFS))
}

/// Whether `member`, in a constructor that is given the profile, may change which id is stored.
/// Any unrecognised role or injector kind fails closed (`true`).
fn may_change_identity(member: &MemberSummary) -> bool {
    if runs_beside(member) {
        return false;
    }
    match &member.role {
        Role::Injector(kind)
            if matches!(
                kind.as_str(),
                "ModifyArg"
                    | "ModifyArgs"
                    | "ModifyVariable"
                    | "ModifyExpressionValue"
                    | "ModifyReturnValue"
                    | "ModifyReceiver"
                    | "Redirect"
                    | "WrapOperation"
            ) =>
        {
            descriptor_touches_identity(&member.descriptor)
        }
        _ => true,
    }
}

/// Whether `call` invokes a game method on the player hierarchy that sets or reloads the UUID.
fn calls_uuid_mutator(call: &crate::runtime::mixin_handlers::CallKey) -> bool {
    let matches_desc = |expected: &str| call.descriptor.is_empty() || call.descriptor == expected;
    (call.name == SET.0 && matches_desc(SET.1))
        || (call.name == LOAD.0 && matches_desc(LOAD.1))
        || (call.name == READ_SAVE.0 && matches_desc(READ_SAVE.1))
        || (call.name == RESTORE_ENTITY.0
            && (call.descriptor.is_empty()
                || call.descriptor == RESTORE_ENTITY.1
                || call.descriptor == RESTORE_PLAYER.1))
}

/// Why `m`, selected on the player's class `owner`, may change the id a player answers.
/// Truly opaque Mixins and unselected super-Mixins are checked by `Selection::mixin_blocker`.
fn changes_uuid(m: &SelectedMixin, owner: &str) -> Option<String> {
    // The woven target itself, one of the player's classes, or the super-Mixin merged above.
    let on_player = |named: &Owner| match named {
        Owner::Target => true,
        Owner::Class(class) => {
            RECEIVERS.contains(&class.as_str()) || m.super_mixin.as_ref() == Some(class)
        }
    };
    let changes = |member: &MemberSummary| {
        let runs_in = |(name, descriptor)| may_run_in(member, owner, name, descriptor);
        let generated = matches!(member.role, Role::Accessor | Role::Invoker);
        member.effects.cut
            || !member.effects.complete()
            || member.effects.reflective()
            || [GET, GET_TEXT, SET].into_iter().any(runs_in)
            // A generated method of a getter's name overrides it, whatever it reads.
            || generated
                && [GET, GET_TEXT].contains(&(member.name.as_str(), member.descriptor.as_str()))
            || member.role == Role::Accessor
                && descriptor_returns_void(&member.descriptor)
                && FIELDS
                    .iter()
                    .any(|(name, _)| member.selectors.iter().any(|s| s.may_select(name)))
            || member.effects.writes.iter().any(|field| {
                FIELDS.contains(&(field.name.as_str(), field.descriptor.as_str()))
                    && on_player(&field.owner)
            })
            // An invoker's call is recorded without a descriptor.
            || member
                .effects
                .calls
                .iter()
                .any(|call| calls_uuid_mutator(call) && on_player(&call.owner))
            || owner == SERVER_PLAYER
                && runs_in(("<init>", SERVER_PLAYER_CTOR))
                && may_change_identity(member)
            || owner == PLAYER
                && runs_in(("<init>", PLAYER_CTOR))
                && may_change_identity(member)
            || [LOAD, READ_SAVE, RESTORE_ENTITY, RESTORE_PLAYER]
                .into_iter()
                .any(runs_in)
                && !runs_beside(member)
    };
    m.summary
        .members
        .iter()
        .find(|member| changes(member))
        .map(|member| format!("{:?} {}", member.role, member.name))
}

/// Why a Mixin on a non-player class may mutate a player's UUID (incomplete, cut, reflective,
/// writing `Entity.uuid`/`stringUUID`, or calling `setUUID`/`load`/`readAdditionalSaveData`/
/// `restoreFrom` on the player hierarchy). Truly opaque Mixins and unselected super-Mixins are
/// checked by `Selection::mixin_blocker`.
fn external_changes_uuid(m: &SelectedMixin) -> Option<String> {
    let on_player = |named: &Owner| match named {
        Owner::Target => false,
        Owner::Class(class) => RECEIVERS.contains(&class.as_str()),
    };
    m.summary
        .members
        .iter()
        .find(|member| {
            member.effects.cut
                || !member.effects.complete()
                || member.effects.reflective()
                || member
                    .effects
                    .calls
                    .iter()
                    .any(|call| calls_uuid_mutator(call) && on_player(&call.owner))
                || member.effects.writes.iter().any(|field| {
                    FIELDS.contains(&(field.name.as_str(), field.descriptor.as_str()))
                        && on_player(&field.owner)
                })
        })
        .map(|member| format!("{:?} {}", member.role, member.name))
}

impl StdHost {
    /// Whether every selected Mixin leaves a server player the UUID the game gave it (module
    /// docs). The Mixins are read once per selection: listeners ask for an id on every tick.
    /// `Absent`: true; `Pending`: false.
    pub(crate) fn player_uuid_kept(&self) -> bool {
        let ask = |touches: &dyn Fn(&SelectedMixin, &str) -> Option<String>| {
            RECEIVERS.iter().all(|owner| {
                self.game_member_untouched(owner, "getUUID()Ljava/util/UUID;", &|m| {
                    touches(m, owner)
                })
            }) && self.game_member_untouched(GAME_PROFILE, "id()Ljava/util/UUID;", &|_| {
                Some("a Mixin on GameProfile".to_owned())
            }) && [PLAYER_LIST, LOGIN_LISTENER].iter().all(|owner| {
                self.game_member_untouched(owner, "Entity.setUUID", &|m| external_changes_uuid(m))
            }) && matches!(self.game_mixins(), GameMixins::Selected(selection) if selection.whole()
                && selection
                    .by_target
                    .values()
                    .flatten()
                    .all(|m| selection.mixin_blocker(m, &external_changes_uuid).is_none()))
        };
        let checked = [
            RECEIVERS[0],
            RECEIVERS[1],
            RECEIVERS[2],
            RECEIVERS[3],
            RECEIVERS[4],
            GAME_PROFILE,
            PLAYER_LIST,
            LOGIN_LISTENER,
        ];
        match self.game_mixins() {
            GameMixins::Absent => true,
            GameMixins::Pending => false,
            // Coverage can be lost after the first answer, so it is asked for each time. Without it
            // `ask` refuses whatever the Mixins say, and logs why.
            GameMixins::Selected(selection)
                if !selection.whole() || !selection.covers(&checked) =>
            {
                let _ = ask(&|_, _| None);
                false
            }
            GameMixins::Selected(selection) => *selection
                .player_uuid_kept
                .get_or_init(|| ask(&changes_uuid)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::events::{
        EventContext, EventFacade, EventFiring, FacadeOriginal, FacadePlayer, GameEvent,
    };
    use crate::runtime::game_object::{player_value, previous_player_value, server_value};
    use crate::runtime::mixin_handlers::testing::javac;
    use crate::runtime::{ClassFile, MethodRef, NativeError, Selection};
    use std::collections::{BTreeMap, BTreeSet};
    use std::sync::Arc;

    const ALEX: u128 = 0x0123_4567_89ab_cdef_0011_2233_4455_6677;
    const TEXT: &str = "01234567-89ab-cdef-0011-223344556677";
    const LIVING: &str = RECEIVERS[3];
    const ENTITY: &str = RECEIVERS[4];

    /// Alex on their second life, during a clone that lends the first.
    fn cloning() -> EventFacade {
        EventFacade {
            players: vec![FacadePlayer {
                uuid: ALEX,
                name: "Alex".into(),
                level: Some("minecraft:overworld".into()),
                entity_id: Some(7),
                session: 1,
                life: 1,
            }],
            ..EventFacade::default()
        }
    }

    fn host() -> StdHost {
        let mut host = StdHost::new();
        host.set_game_event_firing(Some(EventFiring::new(
            GameEvent::PlayerCopy,
            cloning().into(),
            EventContext {
                player: Some(ALEX),
                original: Some(FacadeOriginal {
                    uuid: ALEX,
                    ..FacadeOriginal::default()
                }),
                ..EventContext::default()
            },
        )));
        host
    }

    /// Every getter on the current player, on the clone's original keyed as the earlier life, and
    /// on the original of a façade that counts no life. All answer, or all refuse.
    fn answers(host: &mut StdHost) -> bool {
        let players = [
            player_value(&cloning(), ALEX),
            previous_player_value(&cloning(), ALEX).unwrap(),
            server_value(format!("game/original-player/{ALEX:032x}")),
        ];
        let mut answered = BTreeSet::new();
        for player in &players {
            for owner in [SERVER_PLAYER, ENTITY] {
                for (name, descriptor) in [GET, GET_TEXT] {
                    let r = MethodRef {
                        owner: owner.into(),
                        name: name.into(),
                        descriptor: descriptor.into(),
                    };
                    let answer = host.game_event_call(&r, player, &[]).unwrap();
                    answered.insert(match answer {
                        Ok(value) if name == GET.0 => {
                            assert_eq!(value, crate::runtime::host_jdk_value::uuid(TEXT));
                            true
                        }
                        Ok(value) => {
                            assert_eq!(
                                crate::runtime::game_object::text(&value).map(String::as_str),
                                Some(TEXT)
                            );
                            true
                        }
                        Err(NativeError::UnknownHostCall(refused)) => {
                            assert_eq!(refused, r);
                            false
                        }
                        Err(other) => panic!("{other:?}"),
                    });
                }
            }
        }
        assert_eq!(answered.len(), 1, "the paths differ");
        answered.contains(&true)
    }

    fn unread(target: &str) -> Selection {
        let rows = [("demo/Unread".to_owned(), [target.to_owned()].into())].into();
        Selection::build(&rows, vec![], &|_| None)
    }

    #[test]
    fn an_unread_pending_or_late_selection_refuses_the_uuid() {
        let mut host = host();
        assert!(answers(&mut host));
        host.install_game_mixins(GameMixins::Pending);
        assert!(!answers(&mut host));
        for target in RECEIVERS {
            host.install_game_mixins(GameMixins::Selected(unread(target).into()));
            assert!(!answers(&mut host), "{target}");
        }
        // An unread Mixin anywhere (even on ServerLevel) can call Entity.setUUID, so it refuses.
        let elsewhere = || unread("net/minecraft/server/level/ServerLevel");
        host.install_game_mixins(GameMixins::Selected(elsewhere().into()));
        assert!(!answers(&mut host));
        // Clean whole selection answers, and the kept answer does not outlive what it was read from.
        host.install_game_mixins(GameMixins::Selected(Selection::default().into()));
        assert!(answers(&mut host));
        host.note_late_selection();
        assert!(!answers(&mut host));
        let mut partial = Selection::default();
        partial.mark_incomplete(&[LIVING.to_owned()].into());
        host.install_game_mixins(GameMixins::Selected(partial.into()));
        assert!(!answers(&mut host));
    }

    const STUBS: [(&str, &str); 6] = [
        (
            "net/minecraft/world/entity/Entity.java",
            "package net.minecraft.world.entity; public class Entity { public void setUUID(java.util.UUID id) {} }",
        ),
        (
            "net/minecraft/stats/ServerRecipeBook.java",
            "package net.minecraft.stats; public class ServerRecipeBook {}",
        ),
        (
            "net/minecraft/world/level/storage/ValueInput.java",
            "package net.minecraft.world.level.storage; public interface ValueInput {}",
        ),
        (
            "com/mojang/authlib/GameProfile.java",
            "package com.mojang.authlib; public class GameProfile {}",
        ),
        (
            "com/llamalad7/mixinextras/sugar/ref/LocalRef.java",
            "package com.llamalad7.mixinextras.sugar.ref; public interface LocalRef<T> { void set(T value); }",
        ),
        (
            "org/spongepowered/asm/mixin/injection/ModifyArg.java",
            "package org.spongepowered.asm.mixin.injection; public @interface ModifyArg { String[] method() default {}; At at(); }",
        ),
    ];

    /// One Mixin per case, the class it targets, and whether the UUID still answers.
    const CASES: &[(&str, &str, bool, &str)] = &[
        // The getters, on the declaring class and as an override below it.
        (
            "GetterHead",
            ENTITY,
            false,
            r#"@Inject(method="getUUID",at=@At("HEAD"),cancellable=true) private void x(CallbackInfo ci) {}"#,
        ),
        (
            "TextReturn",
            ENTITY,
            false,
            r#"@Inject(method="getStringUUID",at=@At("RETURN")) private void x(CallbackInfo ci) {}"#,
        ),
        (
            "Override",
            SERVER_PLAYER,
            false,
            "public UUID getUUID() { return null; }",
        ),
        (
            "TextOverride",
            PLAYER,
            false,
            "public String getStringUUID() { return null; }",
        ),
        (
            "Generated",
            PLAYER,
            false,
            r#"@Accessor("other") public abstract UUID getUUID();"#,
        ),
        (
            "Wildcard",
            LIVING,
            false,
            r#"@Inject(method="get*",at=@At("HEAD")) private void x(CallbackInfo ci) {}"#,
        ),
        // The setter and the two fields.
        (
            "Setter",
            ENTITY,
            false,
            r#"@Inject(method="setUUID",at=@At("HEAD")) private void x(CallbackInfo ci) {}"#,
        ),
        (
            "Store",
            ENTITY,
            false,
            r#"@Shadow protected UUID uuid; @Inject(method="tick",at=@At("HEAD")) private void x(CallbackInfo ci) { uuid = null; }"#,
        ),
        (
            "TextStore",
            LIVING,
            false,
            r#"@Shadow protected String stringUUID; @Inject(method="tick",at=@At("HEAD")) private void x(CallbackInfo ci) { stringUUID = null; }"#,
        ),
        (
            "Opened",
            ENTITY,
            false,
            r#"@Accessor("uuid") abstract void demo$set(UUID id);"#,
        ),
        (
            "Calls",
            PLAYER,
            false,
            r#"@Shadow public abstract void setUUID(UUID id); @Inject(method="tick",at=@At("HEAD")) private void x(CallbackInfo ci) { setUUID(null); }"#,
        ),
        (
            "Casts",
            LIVING,
            false,
            r#"@Inject(method="tick",at=@At("HEAD")) private void x(CallbackInfo ci) { ((net.minecraft.world.entity.Entity) (Object) this).setUUID(null); }"#,
        ),
        // The way of the profile, and of a saved id.
        (
            "Profile",
            SERVER_PLAYER,
            false,
            r#"@ModifyArg(method="<init>",at=@At("INVOKE")) private static com.mojang.authlib.GameProfile x(com.mojang.authlib.GameProfile p) { return p; }"#,
        ),
        (
            "Id",
            PLAYER,
            false,
            r#"@ModifyArg(method="<init>",at=@At("INVOKE")) private UUID x(UUID id) { return id; }"#,
        ),
        (
            "Local",
            PLAYER,
            false,
            r#"@Inject(method="<init>",at=@At("HEAD")) private static void x(CallbackInfo ci, com.llamalad7.mixinextras.sugar.ref.LocalRef<Object> p) {}"#,
        ),
        (
            "Loads",
            ENTITY,
            false,
            r#"@ModifyArg(method="load",at=@At("INVOKE")) private int x(int v) { return v; }"#,
        ),
        (
            "Skips",
            ENTITY,
            false,
            r#"@Inject(method="load",at=@At("HEAD"),cancellable=true) private void x(CallbackInfo ci) { }"#,
        ),
        (
            "SuppressProfileRestore",
            PLAYER,
            false,
            r#"@Inject(method="readAdditionalSaveData",at=@At("HEAD"),cancellable=true) private void x(CallbackInfo ci) { }"#,
        ),
        // The shapes the 198-mod pack selects.
        (
            "Reads",
            ENTITY,
            true,
            r#"@Shadow protected UUID uuid; @Accessor("uuid") abstract UUID demo$id(); @Inject(method="tick",at=@At("HEAD")) private void x(CallbackInfo ci) { String.valueOf(uuid); }"#,
        ),
        (
            "Book",
            SERVER_PLAYER,
            true,
            r#"@ModifyArg(method="<init>",at=@At("INVOKE")) private net.minecraft.stats.ServerRecipeBook x(net.minecraft.stats.ServerRecipeBook b) { return b; }"#,
        ),
        (
            "Constructed",
            SERVER_PLAYER,
            true,
            r#"@Inject(method="<init>",at=@At("RETURN")) private void x(com.mojang.authlib.GameProfile p, CallbackInfo ci) {}"#,
        ),
        (
            "Loaded",
            ENTITY,
            true,
            r#"@Inject(method="load",at=@At("HEAD")) private void x(net.minecraft.world.level.storage.ValueInput in, CallbackInfo ci) {}"#,
        ),
        // Another object's field of the same name and type, as a packet has.
        (
            "Foreign",
            LIVING,
            true,
            r#"@Inject(method="tick",at=@At("HEAD")) private void x(CallbackInfo ci) { new Packet().uuid = null; }"#,
        ),
    ];

    #[test]
    fn only_a_mixin_that_can_change_the_uuid_refuses_it() {
        let mut source = String::from(
            "package demo;
             import java.util.UUID;
             import org.spongepowered.asm.mixin.*;
             import org.spongepowered.asm.mixin.gen.*;
             import org.spongepowered.asm.mixin.injection.*;
             import org.spongepowered.asm.mixin.injection.callback.*;
             class Packet { UUID uuid; }
             @Mixin(targets=\"net.minecraft.world.entity.LivingEntity\")
             abstract class Child extends Reads {}
             @Mixin(targets=\"net.minecraft.world.entity.LivingEntity\")
             abstract class BadChild extends Store {}
             @Mixin(targets=\"net.minecraft.world.entity.Entity\")
             class Stopped {
               @Inject(method=\"tick\",at=@At(\"HEAD\")) private void x(CallbackInfo ci) {
                 new Runnable() { public void run() {} }.run();
               }
             }\n",
        );
        for (name, target, _, body) in CASES {
            let target = target.replace('/', ".");
            source += &format!("@Mixin(targets=\"{target}\") abstract class {name} {{ {body} }}\n");
        }
        let mut sources = STUBS.to_vec();
        sources.push(("demo/Mixins.java", &source));
        let Some(files) = javac("facade-uuid", &sources) else {
            return;
        };
        let classes: BTreeMap<_, _> = files
            .into_iter()
            .map(|(name, bytes)| (name, ClassFile::parse(&bytes).unwrap()))
            .collect();
        let select = |mixins: &[(&str, &str)]| {
            let rows: BTreeMap<String, BTreeSet<String>> = mixins
                .iter()
                .map(|(name, target)| (format!("demo/{name}"), [(*target).to_owned()].into()))
                .collect();
            Selection::build(&rows, vec![], &|key| {
                // The nested class whose absence stops a walk.
                classes.get(key).filter(|_| key != "demo/Stopped$1")
            })
        };
        let mut host = host();
        let mut probe = |selection: Selection| {
            host.install_game_mixins(GameMixins::Selected(selection.into()));
            answers(&mut host)
        };
        for (name, target, expected, _) in CASES {
            let selected = select(&[(*name, *target)]);
            let cached = Selection::from_bytes(&selected.to_bytes()).unwrap();
            assert_eq!(probe(selected), *expected, "{name}");
            assert_eq!(probe(cached), *expected, "cached {name}");
        }
        // A super-Mixin is judged with the Mixin that extends it, and must be selected.
        assert!(probe(select(&[("Child", LIVING), ("Reads", ENTITY)])));
        assert!(!probe(select(&[("Child", LIVING)])));
        assert!(!probe(select(&[("BadChild", LIVING), ("Store", ENTITY)])));
        // The unread class may call setUUID.
        let stopped = select(&[("Stopped", ENTITY)]);
        let members = &stopped.on(ENTITY)[0].summary.members;
        assert!(members.iter().any(|member| member.effects.cut));
        assert!(!probe(stopped));
        // A config plugin that may edit the class hides what the Mixin says.
        let mut edited = select(&[("Reads", ENTITY)]);
        edited.replace_mixins(|_, m| Some(Arc::new(m.opaque("its plugin may edit it".into()))));
        assert!(!probe(edited));
    }

    #[test]
    fn b3_uuid_gate_refuses_unfollowed_helpers_reflection_gameprofile_and_cross_class_setuuid() {
        const GAME_PROFILE: &str = "com/mojang/authlib/GameProfile";
        const PLAYER_LIST: &str = "net/minecraft/server/players/PlayerList";
        let source = r#"
package demo;
import java.util.UUID;
import org.spongepowered.asm.mixin.*;
import org.spongepowered.asm.mixin.injection.*;
import org.spongepowered.asm.mixin.injection.callback.*;
interface Mutator { void run(net.minecraft.world.entity.Entity e); }
@Mixin(targets = "net.minecraft.server.level.ServerPlayer")
abstract class CleanTick {
    @Inject(method = "tick", at = @At("HEAD"))
    private void onTick(CallbackInfo ci) {}
}
@Mixin(targets = "net.minecraft.server.level.ServerPlayer")
abstract class InterfaceHelper {
    private static Mutator M;
    @Inject(method = "tick", at = @At("HEAD"))
    private void onTick(CallbackInfo ci) {
        M.run((net.minecraft.world.entity.Entity) (Object) this);
    }
}
@Mixin(targets = "net.minecraft.world.entity.Entity")
abstract class ReflectiveWrite {
    @Inject(method = "tick", at = @At("HEAD"))
    private void onTick(CallbackInfo ci) throws Exception {
        java.lang.reflect.Field f = net.minecraft.world.entity.Entity.class.getDeclaredField("uuid");
        f.set(this, UUID.randomUUID());
    }
}
@Mixin(targets = "com.mojang.authlib.GameProfile")
abstract class ProfileMixin {
    @Inject(method = "id", at = @At("HEAD"), cancellable = true)
    private void onId(CallbackInfo ci) { ci.cancel(); }
}
@Mixin(targets = "net.minecraft.server.players.PlayerList")
abstract class ExternalSetUuid {
    @Inject(method = "placeNewPlayer", at = @At("HEAD"))
    private void onJoin(net.minecraft.world.entity.Entity e, CallbackInfo ci) {
        e.setUUID(null);
    }
}
"#;
        let mut sources = STUBS.to_vec();
        sources.push(("demo/B3Mixins.java", source));
        let Some(files) = javac("facade-uuid-b3", &sources) else {
            return;
        };
        let classes: BTreeMap<_, _> = files
            .into_iter()
            .map(|(name, bytes)| (name, ClassFile::parse(&bytes).unwrap()))
            .collect();
        let select = |mixins: &[(&str, &str)]| {
            let rows: BTreeMap<String, BTreeSet<String>> = mixins
                .iter()
                .map(|(name, target)| (format!("demo/{name}"), [(*target).to_owned()].into()))
                .collect();
            Selection::build(&rows, vec![], &|key| classes.get(key))
        };
        let mut host = host();
        let mut probe = |selection: Selection| {
            host.install_game_mixins(GameMixins::Selected(selection.into()));
            answers(&mut host)
        };
        // Negative twin: clean non-cancellable empty tick hook keeps exact UUID answers.
        assert!(probe(select(&[("CleanTick", SERVER_PLAYER)])));
        // Offending cases: interface helper (opaque, cut=false), reflection, GameProfile Mixin,
        // and cross-class Entity.setUUID call must all refuse.
        assert!(
            !probe(select(&[("InterfaceHelper", SERVER_PLAYER)])),
            "unfollowed interface helper must refuse"
        );
        assert!(
            !probe(select(&[("ReflectiveWrite", ENTITY)])),
            "reflective write must refuse"
        );
        assert!(
            !probe(select(&[("ProfileMixin", GAME_PROFILE)])),
            "GameProfile Mixin must refuse"
        );
        assert!(
            !probe(select(&[("ExternalSetUuid", PLAYER_LIST)])),
            "cross-class Entity.setUUID call must refuse"
        );
    }

    #[test]
    fn bf4_uuid_gate_refuses_cross_class_opaque_incomplete_and_game_load_calls() {
        const SERVER_LEVEL: &str = "net/minecraft/server/level/ServerLevel";
        let source = r#"
package demo;
import org.spongepowered.asm.mixin.*;
import org.spongepowered.asm.mixin.injection.*;
import org.spongepowered.asm.mixin.injection.callback.*;
interface LevelMutator { void run(net.minecraft.world.entity.Entity e); }
@Mixin(targets = "net.minecraft.server.level.ServerPlayer")
abstract class CleanTick2 {
    @Inject(method = "tick", at = @At("HEAD"))
    private void onTick(CallbackInfo ci) {}
}
@Mixin(targets = "net.minecraft.server.level.ServerLevel")
abstract class CrossClassInterfaceHelper {
    private static LevelMutator M;
    @Inject(method = "tick", at = @At("HEAD"))
    private void onTick(net.minecraft.world.entity.Entity e, CallbackInfo ci) {
        M.run(e);
    }
}
@Mixin(targets = "net.minecraft.server.level.ServerLevel")
abstract class CrossClassReflective {
    @Inject(method = "tick", at = @At("HEAD"))
    private void onTick(net.minecraft.world.entity.Entity e, CallbackInfo ci) throws Exception {
        java.lang.reflect.Field f = net.minecraft.world.entity.Entity.class.getDeclaredField("uuid");
        f.set(e, java.util.UUID.randomUUID());
    }
}
@Mixin(targets = "net.minecraft.server.level.ServerPlayer")
abstract class CallsEntityLoad {
    @Shadow public abstract void load(net.minecraft.world.level.storage.ValueInput input);
    @Inject(method = "tick", at = @At("HEAD"))
    private void onTick(CallbackInfo ci) {
        this.load(null);
    }
}
@Mixin(targets = "net.minecraft.server.level.ServerPlayer")
abstract class CallsRestoreFrom {
    @Shadow public abstract void restoreFrom(net.minecraft.server.level.ServerPlayer old, boolean alive);
    @Inject(method = "tick", at = @At("HEAD"))
    private void onTick(CallbackInfo ci) {
        this.restoreFrom(null, false);
    }
}
"#;
        let mut sources = STUBS.to_vec();
        sources.push((
            "net/minecraft/server/level/ServerLevel.java",
            "package net.minecraft.server.level; public class ServerLevel { public void tick(net.minecraft.world.entity.Entity e) {} }",
        ));
        sources.push((
            "net/minecraft/server/level/ServerPlayer.java",
            "package net.minecraft.server.level; public class ServerPlayer extends net.minecraft.world.entity.Entity { public void restoreFrom(ServerPlayer old, boolean alive) {} }",
        ));
        sources.push(("demo/Bf4Mixins.java", source));
        let Some(files) = javac("facade-uuid-bf4", &sources) else {
            return;
        };
        let classes: BTreeMap<_, _> = files
            .into_iter()
            .map(|(name, bytes)| (name, ClassFile::parse(&bytes).unwrap()))
            .collect();
        let select = |mixins: &[(&str, &str)]| {
            let rows: BTreeMap<String, BTreeSet<String>> = mixins
                .iter()
                .map(|(name, target)| (format!("demo/{name}"), [(*target).to_owned()].into()))
                .collect();
            Selection::build(&rows, vec![], &|key| classes.get(key))
        };
        let mut host = host();
        let mut probe = |selection: Selection| {
            host.install_game_mixins(GameMixins::Selected(selection.into()));
            answers(&mut host)
        };
        // Negative twin: clean tick hook on ServerPlayer keeps exact UUID answers.
        assert!(probe(select(&[("CleanTick2", SERVER_PLAYER)])));
        // Reviewer's 3 bypasses + second input of the same kind (restoreFrom, cross-class reflection):
        assert!(
            !probe(select(&[("CrossClassInterfaceHelper", SERVER_LEVEL)])),
            "cross-class unfollowed interface helper on ServerLevel must refuse"
        );
        assert!(
            !probe(select(&[("CrossClassReflective", SERVER_LEVEL)])),
            "cross-class reflective write on ServerLevel must refuse"
        );
        let mut opaque_external = select(&[("CleanTick2", SERVER_LEVEL)]);
        opaque_external.replace_mixins(|_, m| Some(Arc::new(m.opaque("plugin edit".into()))));
        assert!(
            !probe(opaque_external),
            "opaque Mixin on ServerLevel must refuse"
        );
        let mut incomplete_level = select(&[]);
        incomplete_level.mark_incomplete(&[SERVER_LEVEL.to_owned()].into());
        assert!(
            !probe(incomplete_level),
            "incomplete ServerLevel target must refuse"
        );
        assert!(
            !probe(select(&[("CallsEntityLoad", SERVER_PLAYER)])),
            "call to Entity.load must refuse"
        );
        assert!(
            !probe(select(&[("CallsRestoreFrom", SERVER_PLAYER)])),
            "call to ServerPlayer.restoreFrom must refuse"
        );
    }
}

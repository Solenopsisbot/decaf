//! A server player's `NameAndId` (`Player.nameAndId()`) and `PlayerList.isOp(NameAndId)` on the
//! listener façade. The HotSpot bridge (`decaf-hotspot` `bridge/player_identity.rs`) owns the
//! Java record; this module decides which facts it may hold.
//!
//! **What 26.3 does** (javap -c -p of the 26.3 server jar):
//!
//! - `Player.nameAndId()` is `new NameAndId(this.gameProfile)`: a new record on each call, holding
//!   the profile's id and name. `gameProfile` is `private final`, and `PlayerList.respawn` gives
//!   the new `ServerPlayer` the old one's `getGameProfile()`. So every life of one login has the
//!   same identity, and an earlier life's object still answers it.
//! - `PlayerList.isOp(n)` is `ops.contains(n) || server.isSingleplayerOwner(n) &&
//!   server.getWorldData().isAllowCommands()`. A level-0 entry of the list counts.
//!
//! **What the façade does:**
//!
//! - **Identity** comes from the player list the game gave (`FacadePlayer`), only for the login
//!   the receiver belongs to. A relog is another `ServerPlayer`, whose profile the game may have
//!   built again, so the old login's object refuses rather than answer the new one's.
//! - **Operator** is `EventFacade::player_operators`, read by the game at this firing
//!   (`mod/src/server_facts.rs`). The record's id **and** name must be one listed player's:
//!   26.3 matches the list by id but the owner by name, so a mixed pair has no single answer.
//! - **Refusals (counted):** outside a firing; a stopped or failed server; a player the firing
//!   does not list, or lists without a login or a name; another login's object; a pair that is not
//!   one listed player's; a player whose operator state Sunrise's reads do not settle; and a
//!   selected game Mixin that may change the method or the field it reads.
//!
//! The operator fact is the firing's. A listener that ran `/op` itself would read the state from
//! before it: nothing here answers a write (`PlayerList.op`/`deop` stay refused), and any future
//! exact writer must refresh the fact.

use crate::runtime::events::EventFacade;
use crate::runtime::{MethodRef, StdHost, Value};

const PLAYER: &str = "net/minecraft/world/entity/player/Player";
const SERVER_PLAYER: &str = "net/minecraft/server/level/ServerPlayer";
const PLAYER_CTOR: &str = "(Lnet/minecraft/world/level/Level;Lcom/mojang/authlib/GameProfile;)V";
const PLAYER_LIST: &str = "net/minecraft/server/players/PlayerList";
const USER_LIST: &str = "net/minecraft/server/players/StoredUserList";
const NAME_AND_ID: &str = "()Lnet/minecraft/server/players/NameAndId;";
const IS_OP: &str = "(Lnet/minecraft/server/players/NameAndId;)Z";

/// The profile id and name behind the player object `key`, while the façade lists its login.
fn identity(facade: &EventFacade, key: &str) -> Option<(u128, String)> {
    let mut parts = key.strip_prefix("game/player/")?.split('/');
    let hex = parts.next()?;
    let (session, life) = parts.next()?.split_once('.')?;
    let uuid = u128::from_str_radix(hex, 16).ok()?;
    let (session, life) = (session.parse::<u32>().ok()?, life.parse::<u32>().ok()?);
    let player = crate::runtime::game_object::facade_player(facade, uuid)?;
    (hex == format!("{uuid:032x}")
        && player.session != 0
        && player.session == session
        && life <= player.life
        && !player.name.is_empty())
    .then(|| (uuid, player.name.clone()))
}

/// Whether the listed player with this id and name is an operator, if the game settled it.
fn operator(facade: &EventFacade, uuid: u128, name: &str) -> Option<bool> {
    let player = facade.players.iter().find(|player| player.uuid == uuid)?;
    (player.session != 0 && !name.is_empty() && player.name == name)
        .then(|| facade.player_operators.get(&uuid).copied())
        .flatten()
}

impl StdHost {
    /// `Player.nameAndId()` on `receiver`: the id and name the record holds, or `None` when the
    /// call must refuse (module docs).
    pub fn player_name_and_id(&self, receiver: &Value, r: &MethodRef) -> Option<(u128, String)> {
        if r.owner != PLAYER
            || r.name != "nameAndId"
            || r.descriptor != NAME_AND_ID
            || self.unavailable_server_read(receiver, r)
        {
            return None;
        }
        let key = crate::runtime::game_object::handle_key(receiver)?;
        let answer = identity(&self.game_event.as_deref()?.facade, key)?;
        // Inspect both the declaring Mixin and every selected parent. Nothing
        // is exempted by name. The server player list supplies the value.
        // The actual object is a ServerPlayer. A Mixin can add an override
        // there, or replace the profile passed to Player's constructor.
        (self.game_method_untouched(PLAYER, &r.name, NAME_AND_ID, &|_| false)
            && self.game_method_untouched(SERVER_PLAYER, &r.name, NAME_AND_ID, &|_| false)
            && self.game_method_untouched(PLAYER, "<init>", PLAYER_CTOR, &|_| false)
            && self.game_field_untouched(PLAYER, "gameProfile", "Lcom/mojang/authlib/GameProfile;"))
        .then_some(answer)
    }

    /// `PlayerList.isOp` on `receiver` for the record `(uuid, name)`, or `None` when the call
    /// must refuse (module docs).
    pub fn player_list_is_op(
        &self,
        receiver: &Value,
        r: &MethodRef,
        uuid: u128,
        name: &str,
    ) -> Option<bool> {
        if r.owner != PLAYER_LIST
            || r.name != "isOp"
            || r.descriptor != IS_OP
            || crate::runtime::game_object::handle_key(receiver) != Some("game/player-list")
            || self.unavailable_server_read(receiver, r)
        {
            return None;
        }
        let answer = operator(&self.game_event.as_deref()?.facade, uuid, name)?;
        (self.game_method_unselected(PLAYER_LIST, &r.name, IS_OP)
            && self.game_final_field_kept(
                PLAYER_LIST,
                "ops",
                "Lnet/minecraft/server/players/ServerOpList;",
            )
            && self.game_method_unselected(USER_LIST, "contains", "(Ljava/lang/Object;)Z"))
        .then_some(answer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::events::{EventContext, EventFiring, FacadePlayer, GameEvent};
    use crate::runtime::{HostKind, HostRef};

    const ALEX: u128 = 0x0123_4567_89ab_cdef_0011_2233_4455_6677;
    const SAM: u128 = 42;

    fn listed(uuid: u128, name: &str, session: u32, life: u32) -> FacadePlayer {
        FacadePlayer {
            uuid,
            name: name.into(),
            level: Some("minecraft:overworld".into()),
            entity_id: Some(7),
            session,
            life,
        }
    }

    fn method(owner: &str, name: &str, descriptor: &str) -> MethodRef {
        MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        }
    }

    fn player(uuid: u128, life: &str) -> Value {
        Value::Host(HostRef::new(
            HostKind::GameEntity,
            format!("game/player/{uuid:032x}/{life}/7"),
        ))
    }

    fn at(host: &mut StdHost, players: Vec<FacadePlayer>, operators: &[(u128, bool)]) {
        host.set_game_event_firing(Some(EventFiring::new(
            GameEvent::ServerTickStart,
            EventFacade {
                players,
                player_operators: operators.iter().copied().collect(),
                ..EventFacade::default()
            }
            .into(),
            EventContext::default(),
        )));
    }

    #[test]
    fn identity_belongs_to_the_receivers_login() {
        let r = method(PLAYER, "nameAndId", NAME_AND_ID);
        let mut host = StdHost::new();
        let ask = |host: &StdHost, uuid, life| host.player_name_and_id(&player(uuid, life), &r);
        // Outside a firing.
        assert_eq!(ask(&host, ALEX, "2.1"), None);
        at(
            &mut host,
            vec![listed(ALEX, "Alex", 2, 1), listed(SAM, "Sam", 5, 0)],
            &[],
        );
        assert_eq!(ask(&host, ALEX, "2.1"), Some((ALEX, "Alex".into())));
        // Each player is answered their own identity.
        assert_eq!(ask(&host, SAM, "5.0"), Some((SAM, "Sam".into())));
        // The object from before a respawn holds the same final profile.
        assert_eq!(ask(&host, ALEX, "2.0"), Some((ALEX, "Alex".into())));
        // An earlier login, a life not lived yet, no login, and a player who is not here.
        for (uuid, life) in [(ALEX, "1.1"), (ALEX, "2.2"), (ALEX, "0.0"), (7, "2.1")] {
            assert_eq!(ask(&host, uuid, life), None, "{uuid} {life}");
        }
        // A list entry whose name or login the game did not give.
        at(&mut host, vec![listed(ALEX, "", 2, 1)], &[]);
        assert_eq!(ask(&host, ALEX, "2.1"), None);
        at(&mut host, vec![listed(ALEX, "Alex", 0, 0)], &[]);
        assert_eq!(ask(&host, ALEX, "0.0"), None);
        // The relog: only the new login's object answers.
        at(&mut host, vec![listed(ALEX, "Alex", 3, 0)], &[]);
        assert_eq!(ask(&host, ALEX, "2.1"), None);
        assert_eq!(ask(&host, ALEX, "3.0"), Some((ALEX, "Alex".into())));
    }

    #[test]
    fn operator_needs_one_listed_players_id_and_name_and_a_settled_fact() {
        let r = method(PLAYER_LIST, "isOp", IS_OP);
        let list = Value::Host(HostRef::new(HostKind::GameSingleton, "game/player-list"));
        let mut host = StdHost::new();
        let ask = |host: &StdHost, uuid, name| host.player_list_is_op(&list, &r, uuid, name);
        assert_eq!(ask(&host, ALEX, "Alex"), None);
        let players = || vec![listed(ALEX, "Alex", 1, 0), listed(SAM, "Sam", 1, 0)];
        at(&mut host, players(), &[(ALEX, true), (SAM, false)]);
        assert_eq!(ask(&host, ALEX, "Alex"), Some(true));
        assert_eq!(ask(&host, SAM, "Sam"), Some(false));
        // One player's id with another's name, and a player who is not here.
        assert_eq!(ask(&host, SAM, "Alex"), None);
        assert_eq!(ask(&host, ALEX, "Sam"), None);
        assert_eq!(ask(&host, 7, "Alex"), None);
        // The next firing's fact replaces the last one; an unsettled one refuses.
        at(&mut host, players(), &[(ALEX, false)]);
        assert_eq!(ask(&host, ALEX, "Alex"), Some(false));
        assert_eq!(ask(&host, SAM, "Sam"), None);
        // A fact left for a player who has gone is not read.
        at(&mut host, vec![], &[(ALEX, true)]);
        assert_eq!(ask(&host, ALEX, "Alex"), None);
        // Another object is not the player list.
        at(&mut host, players(), &[(ALEX, true)]);
        assert_eq!(
            host.player_list_is_op(&player(ALEX, "1.0"), &r, ALEX, "Alex"),
            None
        );
        // Nor is the list of a server that stopped, in the next server's firing.
        host.start_server_views();
        at(&mut host, players(), &[(ALEX, true)]);
        assert_eq!(ask(&host, ALEX, "Alex"), None);
    }

    // The recorded PlayerEntityMixin inherits a Mixin on LivingEntity.
    // Every copy of each parent must be present and readable. A child that
    // opens gameProfile, or either class changing the getter, must still fail.
    #[test]
    fn the_player_profile_survives_only_a_proven_mixin_chain() {
        use crate::runtime::mixin_handlers::testing::javac;
        use crate::runtime::{ClassFile, GameMixins, Selection};
        use std::collections::{BTreeMap, BTreeSet};
        use std::sync::Arc;
        const LIVING: &str = "net/minecraft/world/entity/LivingEntity";
        let src = r#"package demo;
         import org.spongepowered.asm.mixin.*;
         import org.spongepowered.asm.mixin.gen.*;
         import org.spongepowered.asm.mixin.injection.*;
         import org.spongepowered.asm.mixin.injection.callback.*;
         @Mixin(targets="net.minecraft.world.entity.Entity")
         class Ancestor {
           @Inject(method="baseTick",at=@At("HEAD")) private void onTick(CallbackInfo ci) {}
         }
         @Mixin(targets="net.minecraft.world.entity.LivingEntity")
         class Parent extends Ancestor {
           @Inject(method="tick",at=@At("HEAD")) private void h(CallbackInfo ci) {}
         }
         @Mixin(targets="net.minecraft.world.entity.player.Player")
         class Child extends Parent {
           @Inject(method="travel",at=@At("HEAD")) private void x(CallbackInfo ci) {}
         }
         @Mixin(targets="net.minecraft.world.entity.player.Player")
         class Changed extends Parent {
           @Inject(method="nameAndId",at=@At("HEAD")) private void x(CallbackInfo ci) {}
         }
         @Mixin(targets="net.minecraft.world.entity.LivingEntity")
         class Bad {
           @Inject(method="nameAndId",at=@At("RETURN")) private void x(CallbackInfo ci) {}
         }
         @Mixin(targets="net.minecraft.world.entity.player.Player") class BadChild extends Bad {}
         @Mixin(targets="net.minecraft.world.entity.player.Player")
         class Constructor extends Parent {
           @Inject(method="<init>",at=@At("RETURN")) private void init(CallbackInfo ci) {}
         }
         @Mixin(targets="net.minecraft.world.entity.LivingEntity")
         abstract class ChangedParent {
           @Mutable @Accessor("gameProfile") abstract void demo$set(Object p);
         }
         @Mixin(targets="net.minecraft.world.entity.player.Player")
         abstract class Indirect extends ChangedParent {}
         @Mixin(targets="net.minecraft.world.entity.player.Player")
         abstract class Opened extends Parent {
           @Mutable @Accessor("gameProfile") abstract void demo$set(Object p);
         }
        "#;
        let Some(files) = javac("identity-chain", &[("demo/Parent.java", src)]) else {
            return;
        };
        let classes: BTreeMap<_, _> = files
            .into_iter()
            .map(|(n, b)| (n, ClassFile::parse(&b).unwrap()))
            .collect();
        let mut host = StdHost::new();
        at(&mut host, vec![listed(ALEX, "Alex", 1, 0)], &[(ALEX, true)]);
        let probe = |host: &mut StdHost, selection: Selection| {
            host.install_game_mixins(GameMixins::Selected(selection.into()));
            host.player_name_and_id(
                &player(ALEX, "1.0"),
                &method(PLAYER, "nameAndId", NAME_AND_ID),
            )
        };
        for (child, parent, expected) in [
            ("Child", Some("Parent"), true),
            ("Child", None, false),
            ("Changed", Some("Parent"), false),
            ("Opened", Some("Parent"), false),
            ("BadChild", Some("Bad"), false),
            ("Constructor", Some("Parent"), false),
            ("Indirect", Some("ChangedParent"), false),
        ] {
            let mut rows: BTreeMap<String, BTreeSet<String>> =
                [(format!("demo/{child}"), [PLAYER.to_owned()].into())].into();
            if let Some(p) = parent {
                rows.insert(format!("demo/{p}"), [LIVING.to_owned()].into());
            }
            if parent == Some("Parent") {
                let missing = Selection::build(&rows, vec![], &|key| classes.get(key))
                    .with_empty_field_stores();
                assert_eq!(probe(&mut host, missing), None, "missing ancestor {rows:?}");
                rows.insert(
                    "demo/Ancestor".into(),
                    ["net/minecraft/world/entity/Entity".into()].into(),
                );
            }
            let selected =
                Selection::build(&rows, vec![], &|key| classes.get(key)).with_empty_field_stores();
            let saved = selected.to_bytes();
            let read = || Selection::from_bytes(&saved).unwrap();
            let answer = expected.then(|| (ALEX, "Alex".to_owned()));
            assert_eq!(probe(&mut host, selected), answer, "{rows:?}");
            assert_eq!(probe(&mut host, read()), answer, "cache {rows:?}");
            if expected {
                for changed in ["demo/Child", "demo/Parent", "demo/Ancestor"] {
                    let mut selection = read();
                    selection.replace_mixins(|_, m| {
                        (m.summary.mixin == changed).then(|| Arc::new(m.opaque("an edit".into())))
                    });
                    assert_eq!(probe(&mut host, selection), None, "{changed}");
                }
            }
        }
    }

    #[test]
    fn a_mixin_that_may_change_the_answer_refuses_it() {
        let mut host = StdHost::new();
        at(&mut host, vec![listed(ALEX, "Alex", 1, 0)], &[(ALEX, true)]);
        let list = Value::Host(HostRef::new(HostKind::GameSingleton, "game/player-list"));
        let answers = |host: &StdHost| {
            let identity = method(PLAYER, "nameAndId", NAME_AND_ID);
            let operator = method(PLAYER_LIST, "isOp", IS_OP);
            (
                host.player_name_and_id(&player(ALEX, "1.0"), &identity)
                    .is_some(),
                host.player_list_is_op(&list, &operator, ALEX, "Alex")
                    .is_some(),
            )
        };
        assert_eq!(answers(&host), (true, true));
        // Before the launch's selection is read.
        host.install_game_mixins(crate::runtime::GameMixins::Pending);
        assert_eq!(answers(&host), (false, false));
        // A Mixin that cannot be read, on each class an answer stands for.
        for (target, expected) in [
            ("net/minecraft/server/level/ServerLevel", (true, true)),
            (PLAYER, (false, true)),
            (SERVER_PLAYER, (false, true)),
            (PLAYER_LIST, (true, false)),
            (USER_LIST, (true, false)),
        ] {
            let selected = [("demo/Unread".to_owned(), [target.to_owned()].into())].into();
            host.install_game_mixins(crate::runtime::GameMixins::Selected(
                crate::runtime::Selection::build(&selected, vec![], &|_| None)
                    .with_empty_field_stores()
                    .into(),
            ));
            assert_eq!(answers(&host), expected, "{target}");
        }
    }
}

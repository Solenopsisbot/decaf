//! A server player's `Abilities` (`Player.getAbilities()`) on the listener façade.
//!
//! **What 26.3 does** (javap -c -p of the 26.3 server jar, JDK 25.0.5+8):
//!
//! - `Player` declares `private final Abilities abilities`, and `getAbilities()` is
//!   `aload_0; getfield abilities; areturn`. Each `ServerPlayer` therefore keeps one `Abilities`
//!   object for its whole life. `PlayerList.respawn` builds a new `ServerPlayer` (a death, the End
//!   exit that shows the credits), and that new player has a new `Abilities`. A dimension change
//!   keeps the player, and so the object.
//! - `Abilities` extends `Object`. It has no interfaces and overrides none of `equals`, `hashCode`
//!   or `toString`. It has five public `boolean` fields (`invulnerable`, `flying`, `mayfly`,
//!   `instabuild`, `mayBuild`) and two private `float` fields (`flyingSpeed`, `walkingSpeed`).
//!   `getFlyingSpeed()` and `getWalkingSpeed()` are each `getfield; freturn` of their field.
//!
//! **What the façade does:**
//!
//! - **The facts.** At each firing that has a server host, the game reads every online player's
//!   abilities into `EventFacade::player_abilities` (`mod/src/server_facts.rs`, from Sunrise's
//!   `player_abilities`, which reads the server player's own `Abilities`). While a listener
//!   runs, only a mod's write could change them, and the HotSpot bridge refuses a write to a
//!   shim field (counted). So a read answers the live value. That holds only while nothing
//!   writes game mode or abilities exactly (today `ServerPlayer#setGameMode` and
//!   `onUpdateAbilities` are signatures only): any future exact writer must refresh
//!   `EventFacade::player_abilities`, or a later read in the same firing would be stale.
//! - **Identity.** `getAbilities()` on a player's current life answers
//!   `game/server-owned/abilities/<uuid>/<session>.<life>`. That is one key per life, so one Java
//!   object per life, as in 26.3. The key is a `server-owned` singleton, so it carries the
//!   server attempt's scope (`StdHost::scope_server_level`), ends with the server
//!   (`game_object::ends_with_the_server`), and crosses to HotSpot as the exact `Abilities` shim
//!   (`decaf-hotspot` `server_objects::owned_class`).
//! - **Refusals (counted).** A read refuses when it is:
//!   - outside a firing;
//!   - on a stopped server's object;
//!   - on an earlier life's object (it keeps the values the old player had when it was
//!     replaced, which the game no longer gives);
//!   - for a player the firing has no abilities for;
//!   - for any member or field of `Abilities` that is not listed here.
//!
//!   No answer is a default that merely looks like survival mode.

use crate::runtime::events::{EventFacade, FacadeAbilities};
use crate::runtime::{MethodRef, NativeError, StdHost, Value};

/// `net.minecraft.world.entity.player.Abilities`.
pub(crate) const ABILITIES: &str = "net/minecraft/world/entity/player/Abilities";
/// `Player.getAbilities()`'s descriptor.
const GETTER: &str = "()Lnet/minecraft/world/entity/player/Abilities;";
/// The key family of a player life's `Abilities`.
pub(crate) const PREFIX: &str = "game/server-owned/abilities/";

/// Whether `r` is `Player.getAbilities()`, through `Player` or `ServerPlayer` (the only owners a
/// call on a server player's handle can name for it; 26.3 declares it on `Player` alone).
pub(crate) fn is_getter(r: &MethodRef) -> bool {
    r.name == "getAbilities"
        && r.descriptor == GETTER
        && matches!(
            r.owner.as_str(),
            "net/minecraft/world/entity/player/Player" | "net/minecraft/server/level/ServerPlayer"
        )
}

/// The key of the `Abilities` that `receiver` (a `game/player/…` key) holds: `Some` only when
/// `receiver` is the player's current life, the façade lists the player with a known session,
/// and the firing read their abilities.
pub(crate) fn abilities_value(facade: &EventFacade, receiver: &str, uuid: u128) -> Option<Value> {
    let player = crate::runtime::game_object::facade_player(facade, uuid)?;
    let current = crate::runtime::game_object::listed_player(player);
    if player.session == 0 || crate::runtime::game_object::handle_key(&current) != Some(receiver) {
        return None;
    }
    facade.player_abilities.get(&uuid)?;
    Some(crate::runtime::game_object::server_value(format!(
        "{PREFIX}{uuid:032x}/{}.{}",
        player.session, player.life
    )))
}

/// The firing's facts for the `Abilities` object that `key` names, while it is still the one its
/// player holds (the same session and life as the façade lists). `None` refuses.
pub(crate) fn facts<'a>(facade: &'a EventFacade, key: &str) -> Option<&'a FacadeAbilities> {
    let (hex, life) = key.strip_prefix(PREFIX)?.split_once('/')?;
    let uuid = (hex.len() == 32)
        .then(|| u128::from_str_radix(hex, 16).ok())
        .flatten()
        .filter(|uuid| format!("{uuid:032x}") == hex)?;
    let player = crate::runtime::game_object::facade_player(facade, uuid)?;
    (player.session != 0 && life == format!("{}.{}", player.session, player.life))
        .then(|| facade.player_abilities.get(&uuid))
        .flatten()
}

/// A method of `Abilities` from `facts`: the two speed getters. `None` for anything else.
fn method(facts: &FacadeAbilities, r: &MethodRef, args: &[Value]) -> Option<Value> {
    if r.owner != ABILITIES || !args.is_empty() {
        return None;
    }
    match (r.name.as_str(), r.descriptor.as_str()) {
        ("getFlyingSpeed", "()F") => Some(Value::Float(f64::from(facts.flying_speed))),
        ("getWalkingSpeed", "()F") => Some(Value::Float(f64::from(facts.walking_speed))),
        _ => None,
    }
}

/// A field of `Abilities` from `facts`, by its 26.3 name and type. `None` for anything else.
fn field(facts: &FacadeAbilities, r: &MethodRef) -> Option<Value> {
    if r.owner != ABILITIES {
        return None;
    }
    let flag = |value: bool| Some(Value::Int(i32::from(value)));
    match (r.name.as_str(), r.descriptor.as_str()) {
        ("invulnerable", "Z") => flag(facts.invulnerable),
        ("flying", "Z") => flag(facts.flying),
        ("mayfly", "Z") => flag(facts.mayfly),
        ("instabuild", "Z") => flag(facts.instabuild),
        ("mayBuild", "Z") => flag(facts.may_build),
        ("flyingSpeed", "F") => Some(Value::Float(f64::from(facts.flying_speed))),
        ("walkingSpeed", "F") => Some(Value::Float(f64::from(facts.walking_speed))),
        _ => None,
    }
}

impl StdHost {
    /// The facts for the abilities handle `receiver`, or `None` when the read must refuse
    /// (no firing, a stopped server's object, an earlier life's object, no facts).
    fn abilities_facts(&self, receiver: &Value, key: &str) -> Option<FacadeAbilities> {
        if self.stale_server(receiver) {
            return None;
        }
        facts(&self.game_event.as_deref()?.facade, key).copied()
    }

    /// A call on an abilities handle (`key` starts with [`PREFIX`]). It is always answered here:
    /// either from the firing's facts or as a refusal (`UnknownHostCall`, counted).
    pub(crate) fn abilities_call(
        &self,
        receiver: &Value,
        key: &str,
        r: &MethodRef,
        args: &[Value],
    ) -> Result<Value, NativeError> {
        self.abilities_facts(receiver, key)
            .and_then(|facts| method(&facts, r, args))
            .ok_or_else(|| NativeError::UnknownHostCall(r.clone()))
    }

    /// A field read of `Abilities`. `None` when the receiver is not an abilities handle (some
    /// other object's field). Otherwise the read is answered here, from the firing's facts or as
    /// a refusal (`UnknownHostCall`, counted), and never falls through to a neutral value.
    pub(crate) fn abilities_field(
        &self,
        receiver: &Value,
        r: &MethodRef,
    ) -> Option<Result<Value, NativeError>> {
        let key = crate::runtime::game_object::handle_key(receiver)?;
        if !key.starts_with(PREFIX) {
            return None;
        }
        Some(
            self.abilities_facts(receiver, key)
                .and_then(|facts| field(&facts, r))
                .ok_or_else(|| NativeError::UnknownHostCall(r.clone())),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::events::{EventContext, EventFiring, FacadePlayer, GameEvent};
    use crate::runtime::{HostKind, HostRef};
    use std::sync::Arc;

    const UUID: u128 = 0x0123_4567_89ab_cdef_0011_2233_4455_6677;

    fn member(owner: &str, name: &str, descriptor: &str) -> MethodRef {
        MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        }
    }

    /// Creative mode's abilities as `GameType.updatePlayerAbilities` sets them (26.3: `mayfly`,
    /// `instabuild`, `invulnerable` true), with vanilla's default speeds (0.05, 0.1), flying.
    fn creative() -> FacadeAbilities {
        FacadeAbilities {
            invulnerable: true,
            flying: true,
            mayfly: true,
            instabuild: true,
            may_build: true,
            flying_speed: 0.05,
            walking_speed: 0.1,
        }
    }

    fn facade(session: u32, life: u32, abilities: Option<FacadeAbilities>) -> EventFacade {
        EventFacade {
            players: vec![FacadePlayer {
                uuid: UUID,
                name: "Alex".into(),
                level: Some("minecraft:overworld".into()),
                entity_id: Some(7),
                session,
                life,
            }],
            player_abilities: abilities.into_iter().map(|a| (UUID, a)).collect(),
            ..EventFacade::default()
        }
    }

    fn player(session: u32, life: u32) -> String {
        format!("game/player/{UUID:032x}/{session}.{life}/7")
    }

    #[test]
    fn the_getter_answers_one_key_per_life_and_only_for_the_current_life() {
        let f = facade(1, 2, Some(creative()));
        let value = abilities_value(&f, &player(1, 2), UUID).unwrap();
        let Value::Host(handle) = &value else {
            panic!("{value:?}")
        };
        assert_eq!(handle.kind(), HostKind::GameSingleton);
        assert_eq!(
            handle.key(),
            format!("game/server-owned/abilities/{UUID:032x}/1.2")
        );
        assert!(handle.canonical());
        assert!(crate::runtime::game_object::ends_with_the_server(handle));
        assert_eq!(
            crate::runtime::game_object::declared_types(handle.key()),
            &[ABILITIES]
        );
        // The same life asked again: the same key, so the same object.
        assert_eq!(abilities_value(&f, &player(1, 2), UUID), Some(value));
        // An earlier life (the clone's old player), or another login's: refused.
        assert_eq!(abilities_value(&f, &player(1, 1), UUID), None);
        assert_eq!(abilities_value(&f, &player(0, 2), UUID), None);
        // A key without the entity id is not this player's object either.
        assert_eq!(
            abilities_value(&f, &format!("game/player/{UUID:032x}/1.2"), UUID),
            None
        );
        // No facts for the player, or an unlisted session: refused.
        assert_eq!(
            abilities_value(&facade(1, 2, None), &player(1, 2), UUID),
            None
        );
        assert_eq!(
            abilities_value(&facade(0, 0, Some(creative())), &player(0, 0), UUID),
            None
        );
        assert!(is_getter(&member(
            "net/minecraft/server/level/ServerPlayer",
            "getAbilities",
            GETTER
        )));
        assert!(!is_getter(&member(
            "net/minecraft/world/entity/LivingEntity",
            "getAbilities",
            GETTER
        )));
    }

    #[test]
    fn reads_answer_the_firings_facts_for_the_current_life_only() {
        let mut host = StdHost::new();
        let key = format!("{PREFIX}{UUID:032x}/1.2");
        let receiver = Value::Host(HostRef::new(HostKind::GameSingleton, &key));
        let f = |name: &str, desc: &str| member(ABILITIES, name, desc);
        // Outside a firing every read refuses.
        assert!(matches!(
            host.abilities_field(&receiver, &f("instabuild", "Z")),
            Some(Err(NativeError::UnknownHostCall(_)))
        ));
        host.game_event = Some(Box::new(EventFiring::new(
            GameEvent::ServerTickStart,
            Arc::new(facade(1, 2, Some(creative()))),
            EventContext::default(),
        )));
        let read = |host: &StdHost, name: &str, desc: &str| {
            host.abilities_field(&receiver, &f(name, desc)).unwrap()
        };
        assert_eq!(read(&host, "invulnerable", "Z").unwrap(), Value::Int(1));
        assert_eq!(read(&host, "flying", "Z").unwrap(), Value::Int(1));
        assert_eq!(read(&host, "mayfly", "Z").unwrap(), Value::Int(1));
        assert_eq!(read(&host, "instabuild", "Z").unwrap(), Value::Int(1));
        assert_eq!(read(&host, "mayBuild", "Z").unwrap(), Value::Int(1));
        // The speeds are Java floats: 0.05f widens to the same double Java's `(double) 0.05f`
        // gives, not to 0.05.
        assert_eq!(
            read(&host, "flyingSpeed", "F").unwrap(),
            Value::Float(f64::from(0.05f32))
        );
        assert_eq!(
            host.abilities_call(&receiver, &key, &f("getWalkingSpeed", "()F"), &[])
                .unwrap(),
            Value::Float(f64::from(0.1f32))
        );
        // Anything else of Abilities refuses: a setter, an unknown field, a wrong owner.
        assert!(
            host.abilities_call(
                &receiver,
                &key,
                &f("setWalkingSpeed", "(F)V"),
                &[Value::Float(1.0)]
            )
            .is_err()
        );
        assert!(read(&host, "mayFly", "Z").is_err());
        assert!(
            host.abilities_field(&receiver, &member("a/B", "instabuild", "Z"))
                .unwrap()
                .is_err()
        );
        // Another object's field is not this module's.
        let other = Value::Host(HostRef::new(
            HostKind::GameSingleton,
            "game/server-owned/ops",
        ));
        assert!(
            host.abilities_field(&other, &f("instabuild", "Z"))
                .is_none()
        );
        // The next firing gives new facts: the same object reads them.
        let mut survival = creative();
        (
            survival.invulnerable,
            survival.flying,
            survival.mayfly,
            survival.instabuild,
        ) = (false, false, false, false);
        host.game_event = Some(Box::new(EventFiring::new(
            GameEvent::ServerTickEnd,
            Arc::new(facade(1, 2, Some(survival))),
            EventContext::default(),
        )));
        assert_eq!(read(&host, "instabuild", "Z").unwrap(), Value::Int(0));
        assert_eq!(read(&host, "mayBuild", "Z").unwrap(), Value::Int(1));
        // After a respawn (life 3) the life-2 object refuses: the game gives only the new one's.
        host.game_event = Some(Box::new(EventFiring::new(
            GameEvent::ServerTickEnd,
            Arc::new(facade(1, 3, Some(creative()))),
            EventContext::default(),
        )));
        assert!(read(&host, "instabuild", "Z").is_err());
        // A malformed key never names a player.
        assert!(
            facts(
                &facade(1, 2, Some(creative())),
                &format!("{PREFIX}{UUID:x}/1.2")
            )
            .is_none()
        );
    }
}

//! `NameAndId` and the two calls that carry it: `Player.nameAndId()` and `PlayerList.isOp`.
//!
//! 26.3's `NameAndId` is a final record of a `UUID` and a `String`. Its canonical constructor is
//! `Record.<init>` and two field stores, and `equals`, `hashCode` and `toString` are
//! `ObjectMethods`' (`javap -c -p` of the server jar). So the JVM object keeps both components in
//! its real fields, as `item_values.rs` does for its records. It is a value: one a mod keeps stays
//! what it was after the player leaves, and `isOp` asks about the pair it holds.
//!
//! `nameAndId()` makes a new record on each call, as 26.3 does. Its components come from the login's
//! profile. Player.<init> and readAdditionalSaveData set the entity UUID from that profile,
//! and PlayerList.respawn passes the same profile to the replacement player.
//!
//! Which player may be answered, and whether they are an operator, is the host's
//! (`horizon-native-java` `facade_identity.rs`). The record's other constructors, its JSON
//! members and `CODEC` stay with the host, which counts them.
use super::item_values::{Call, kind, read_field};
use super::*;

pub(super) const NAME_AND_ID: &str = "net/minecraft/server/players/NameAndId";
const NAME_AND_ID_DESC: &str = "Lnet/minecraft/server/players/NameAndId;";
const UUID_DESC: &str = "Ljava/util/UUID;";
const STRING_DESC: &str = "Ljava/lang/String;";
const CTOR: &str = "(Ljava/util/UUID;Ljava/lang/String;)V";
const PLAYER: &str = "net/minecraft/world/entity/player/Player";
const PLAYER_LIST: &str = "net/minecraft/server/players/PlayerList";

/// Only an answered host UUID matching this player's known life can be materialized.
/// No fallback to a fabricated UUID for a counted or stale receiver.
pub(super) fn matches_uuid(bits: u128, key: &str) -> bool {
    key == format!(
        "{:08x}-{:04x}-{:04x}-{:04x}-{:012x}",
        bits >> 96,
        (bits >> 80) as u16,
        (bits >> 64) as u16,
        (bits >> 48) as u16,
        bits & 0xffff_ffff_ffff
    )
}

fn new_uuid<'l>(env: &mut JNIEnv<'l>, uuid: u128) -> Result<JObject<'l>, Fail> {
    Ok(env.new_object(
        "java/util/UUID",
        "(JJ)V",
        &[JValue::Long((uuid >> 64) as i64), JValue::Long(uuid as i64)],
    )?)
}

pub(super) struct Profile {
    id: GlobalRef,
    name: Option<(String, GlobalRef)>,
}

impl State {
    fn player_profile(
        &mut self,
        env: &mut JNIEnv,
        receiver: i64,
        bits: u128,
    ) -> Result<&mut Profile, Fail> {
        let Some(Value::Host(player)) = self.handles.get(receiver) else {
            return Err(Fail::Refuse("unknown player handle".into()));
        };
        let Some((uuid, (session, _))) = player_key_life(player.key()) else {
            return Err(Fail::Refuse("unknown player login".into()));
        };
        if uuid != bits || session == 0 || self.server_stopped {
            return Err(Fail::Refuse("player profile does not match a login".into()));
        }
        Ok(match self.player_profiles.entry((uuid, session)) {
            std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
            std::collections::hash_map::Entry::Vacant(e) => {
                let object = new_uuid(env, bits)?;
                e.insert(Profile {
                    id: env.new_global_ref(object)?,
                    name: None,
                })
            }
        })
    }

    pub(super) fn player_uuid<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        receiver: i64,
        bits: u128,
    ) -> Result<JObject<'l>, Fail> {
        let profile = self.player_profile(env, receiver, bits)?;
        Ok(env.new_local_ref(&profile.id)?)
    }
}

/// Construct the new record with the state released. Both components stay rooted by the locals.
pub(super) fn new_name_and_id<'l>(
    env: &mut JNIEnv<'l>,
    id: JObject<'l>,
    name: JObject<'l>,
) -> Result<JObject<'l>, Fail> {
    // A counted constructor would leave the record without its fields.
    let before = item_values::counted_total(env)?;
    let made = env.new_object(
        NAME_AND_ID,
        CTOR,
        &[JValue::Object(&id), JValue::Object(&name)],
    )?;
    if item_values::counted_total(env)? != before {
        return Err(Fail::Refuse("player identity record was counted".into()));
    }
    Ok(made)
}

impl State {
    /// The pinned shim class, checked once per session (`Carriers.isNameAndIdSurface`).
    fn name_and_id_surface(&mut self, env: &mut JNIEnv) -> Result<bool, Fail> {
        if let Some(known) = self.item_values.identity_surface {
            return Ok(known);
        }
        let known = env
            .call_static_method("decaf/rt/Carriers", "isNameAndIdSurface", "()Z", &[])?
            .z()?;
        self.item_values.identity_surface = Some(known);
        Ok(known)
    }

    /// Whether `obj` is a `NameAndId` whose fields this module's constructor stored.
    fn owns_name_and_id(&mut self, env: &mut JNIEnv, obj: &JObject) -> Result<bool, Fail> {
        if obj.is_null() || !self.is_instance_of(env, obj, NAME_AND_ID)? {
            return Ok(false);
        }
        let value = self.decode_value(env, obj, NAME_AND_ID_DESC)?;
        Ok(self
            .handles
            .id(&value)
            .filter(|id| self.handles.java_origin(*id))
            .is_some_and(|id| self.handles.record(id) == kind::NAME_AND_ID))
    }

    /// Answers `Player.nameAndId()`, `PlayerList.isOp` and the record's own members. `None`
    /// leaves the call to the host, which refuses and counts it.
    pub(super) fn player_identity_answer<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        route: &Route,
        receiver: Option<&Value>,
        recv: &JObject,
        args: Option<&JObjectArray>,
    ) -> Result<Option<Produced<'l>>, Fail> {
        let r = &route.member;
        let name = r.name.as_str();
        let desc = r.descriptor.as_str();
        let asked = match r.owner.as_str() {
            NAME_AND_ID => true,
            PLAYER => name == "nameAndId",
            PLAYER_LIST => name == "isOp",
            _ => false,
        };
        let Some(receiver) = receiver else {
            return Ok(None);
        };
        if !asked
            || route.kind != RouteKind::Virtual
            || recv.is_null()
            || !self.facts.pinned_fabric_surface()
            || !self.routes.uses_facts(&self.facts)
            || !self.name_and_id_surface(env)?
            || !self.backend.host().game_class_exact(NAME_AND_ID)
        {
            return Ok(None);
        }
        let args = args.filter(|a| !a.is_null());
        let arity = args.map_or(Ok(0), |a| env.get_array_length(a))? as usize;
        let answer = if r.owner == PLAYER {
            // The host checks the descriptor, the receiver's key and its login.
            let Some((uuid, name)) = self.backend.host().player_name_and_id(receiver, r) else {
                return Ok(None);
            };
            if arity != 0 {
                return Ok(None);
            }
            let Some(handle) = self.handles.id(receiver) else {
                return Ok(None);
            };
            let profile = self.player_profile(env, handle, uuid)?;
            if profile.name.is_none() {
                let string = env.new_string(&name)?;
                profile.name = Some((name.clone(), env.new_global_ref(string)?));
            }
            let Some((known, string)) = &profile.name else {
                return Ok(None);
            };
            if known != &name {
                return Ok(None);
            }
            Produced::ItemValue(Call::NameAndId {
                uuid: env.new_local_ref(&profile.id)?,
                name: env.new_local_ref(string)?,
            })
        } else if r.owner == PLAYER_LIST {
            if arity != 1 {
                return Ok(None);
            }
            // `isOp(null)` throws in 26.3 with a JDK-built message: refused, not imitated.
            let record = self
                .record_operand(env, args.unwrap(), 0, NAME_AND_ID_DESC)?
                .l()?;
            if !self.owns_name_and_id(env, &record)? {
                return Ok(None);
            }
            let id = env.get_field(&record, "id", UUID_DESC)?.l()?;
            let text = env.get_field(&record, "name", STRING_DESC)?.l()?;
            if id.is_null() || text.is_null() {
                return Ok(None);
            }
            // `UUID` is final, so these run no mod code.
            let mut half = |name: &str| -> Result<u128, Fail> {
                let bits = env.call_method(&id, name, "()J", &[])?.j()?;
                Ok(u128::from(bits as u64))
            };
            let high = half("getMostSignificantBits")?;
            let uuid = (high << 64) | half("getLeastSignificantBits")?;
            let text = JString::from(text);
            let text = String::from(env.get_string(&text)?);
            let Some(operator) = self
                .backend
                .host()
                .player_list_is_op(receiver, r, uuid, &text)
            else {
                return Ok(None);
            };
            Produced::Value(Value::Int(i32::from(operator)), Arc::clone(&route.result))
        } else if route.is_constructor {
            let Some(id) = self
                .handles
                .id(receiver)
                .filter(|id| self.handles.java_origin(*id) && self.handles.record(*id) == 0)
            else {
                return Ok(None);
            };
            if !java_allocated(receiver) || desc != CTOR || arity != 2 {
                return Ok(None);
            }
            let args = args.unwrap();
            let uuid = self.record_operand(env, args, 0, UUID_DESC)?;
            let text = self.record_operand(env, args, 1, STRING_DESC)?;
            env.set_field(recv, "id", UUID_DESC, uuid.borrow())?;
            env.set_field(recv, "name", STRING_DESC, text.borrow())?;
            self.handles.mark_record(id, kind::NAME_AND_ID);
            Produced::Value(Value::Void, Arc::clone(&route.result))
        } else {
            if !self.owns_name_and_id(env, recv)? {
                return Ok(None);
            }
            match (name, desc, arity) {
                ("id", "()Ljava/util/UUID;", 0) => read_field(env, recv, "id", UUID_DESC, route)?,
                ("name", "()Ljava/lang/String;", 0) => {
                    read_field(env, recv, "name", STRING_DESC, route)?
                }
                ("equals", "(Ljava/lang/Object;)Z", 1) => {
                    let other = env.get_object_array_element(args.unwrap(), 0)?;
                    let equal = if env.is_same_object(recv, &other)? {
                        true
                    } else if other.is_null() || !self.is_instance_of(env, &other, NAME_AND_ID)? {
                        false
                    } else if !self.owns_name_and_id(env, &other)? {
                        // A counted record has no fields to compare.
                        return Ok(None);
                    } else {
                        same_component(env, recv, &other, "id", UUID_DESC)?
                            && same_component(env, recv, &other, "name", STRING_DESC)?
                    };
                    Produced::Value(Value::Int(i32::from(equal)), Arc::clone(&route.result))
                }
                ("hashCode", "()I", 0) => {
                    let id = component_hash(env, recv, "id", UUID_DESC)?;
                    let text = component_hash(env, recv, "name", STRING_DESC)?;
                    let hash = id.wrapping_mul(31).wrapping_add(text);
                    Produced::Value(Value::Int(hash), Arc::clone(&route.result))
                }
                ("toString", "()Ljava/lang/String;", 0) => {
                    let id = component_text(env, recv, "id", UUID_DESC)?;
                    let text = component_text(env, recv, "name", STRING_DESC)?;
                    let line = env.new_string(format!("NameAndId[id={id}, name={text}]"))?;
                    Produced::GlobalObject(line.into())
                }
                _ => return Ok(None),
            }
        };
        self.backend.host_calls += 1;
        Ok(Some(answer))
    }
}

// The components are a `UUID` and a `String`, both final JDK classes: `Objects` runs no mod code.

fn same_component(
    env: &mut JNIEnv,
    left: &JObject,
    right: &JObject,
    field: &str,
    ty: &str,
) -> Result<bool, Fail> {
    let left = env.get_field(left, field, ty)?.l()?;
    let right = env.get_field(right, field, ty)?.l()?;
    Ok(env
        .call_static_method(
            "java/util/Objects",
            "equals",
            "(Ljava/lang/Object;Ljava/lang/Object;)Z",
            &[JValue::Object(&left), JValue::Object(&right)],
        )?
        .z()?)
}

fn component_hash(env: &mut JNIEnv, record: &JObject, field: &str, ty: &str) -> Result<i32, Fail> {
    let value = env.get_field(record, field, ty)?.l()?;
    Ok(env
        .call_static_method(
            "java/util/Objects",
            "hashCode",
            "(Ljava/lang/Object;)I",
            &[JValue::Object(&value)],
        )?
        .i()?)
}

fn component_text(
    env: &mut JNIEnv,
    record: &JObject,
    field: &str,
    ty: &str,
) -> Result<String, Fail> {
    let value = env.get_field(record, field, ty)?.l()?;
    let text = env
        .call_static_method(
            "java/util/Objects",
            "toString",
            "(Ljava/lang/Object;)Ljava/lang/String;",
            &[JValue::Object(&value)],
        )?
        .l()?;
    let text = JString::from(text);
    let text = String::from(env.get_string(&text)?);
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bridge::{Facts, State, install, retrying, scope, with};
    use crate::vm::{Vm, VmConfig};
    use horizon_native_java::events::{
        EventContext, EventFacade, EventFiring, FacadePlayer, FacadeTeam, FacadeVisibility,
        GameEvent,
    };
    use std::process::Command;

    const ID: u128 = 0x0123_4567_89ab_cdef_8011_2233_4455_6677;
    const TEXT: &str = "01234567-89ab-cdef-8011-223344556677";

    /// One listed player at this login and life, with this operator fact.
    fn set_firing(session: u32, life: u32, operator: Option<bool>) {
        let facade = EventFacade {
            players: vec![FacadePlayer {
                uuid: ID,
                name: "Alex".into(),
                level: Some("minecraft:overworld".into()),
                entity_id: Some(7),
                session,
                life,
            }],
            player_operators: operator.into_iter().map(|op| (ID, op)).collect(),
            ..EventFacade::default()
        };
        with(|s| {
            s.backend
                .host()
                .set_game_event_firing(Some(EventFiring::new(
                    GameEvent::ServerTickStart,
                    facade.into(),
                    EventContext::default(),
                )));
        });
    }

    const SAM: u128 = 42;

    /// A server tick with Alex and Sam online (session 1, life 0) and these shift-key flags.
    fn set_shift_keys(keys: &[(u128, bool)]) {
        set_two_players(EventFacade {
            player_shift_keys: keys.iter().copied().collect(),
            ..EventFacade::default()
        });
    }

    /// The same tick with these invisible flags. Nobody spectates or is on a team.
    fn set_invisible(flags: &[(u128, bool)]) {
        let own = |invisible| FacadeVisibility {
            spectator: Some(false),
            invisible: Some(invisible),
            team: FacadeTeam::NoTeam,
        };
        set_two_players(EventFacade {
            player_visibility: flags.iter().map(|(id, flag)| (*id, own(*flag))).collect(),
            ..EventFacade::default()
        });
    }

    fn set_two_players(facts: EventFacade) {
        let listed = |uuid, name: &str, entity_id| FacadePlayer {
            uuid,
            name: name.into(),
            level: Some("minecraft:overworld".into()),
            entity_id: Some(entity_id),
            session: 1,
            life: 0,
        };
        let facade = EventFacade {
            players: vec![listed(ID, "Alex", 7), listed(SAM, "Sam", 8)],
            ..facts
        };
        let firing = EventFiring::new(
            GameEvent::ServerTickStart,
            facade.into(),
            EventContext::default(),
        );
        with(|s| s.backend.host().set_game_event_firing(Some(firing)));
    }

    fn shift_key(env: &mut JNIEnv, player: &JObject) -> jni::errors::Result<bool> {
        env.call_method(player, "isShiftKeyDown", "()Z", &[])?.z()
    }

    const BLOCK_POS: &str = "net/minecraft/core/BlockPos";

    /// The same tick with these blocks.
    fn set_blocks(blocks: &[(u128, [i32; 3])]) {
        set_two_players(EventFacade {
            player_block_positions: blocks.iter().copied().collect(),
            ..EventFacade::default()
        });
    }

    fn block_position<'l>(
        env: &mut JNIEnv<'l>,
        player: &JObject,
    ) -> jni::errors::Result<JObject<'l>> {
        env.call_method(player, "blockPosition", format!("()L{BLOCK_POS};"), &[])?
            .l()
    }

    /// Whether the call gave no position: it threw, or its answer refuses every use (#705).
    fn no_block(env: &mut JNIEnv, answer: jni::errors::Result<JObject>) -> bool {
        match answer {
            Ok(pos) if !pos.is_null() => {
                let x = env.call_method(&pos, "getX", "()I", &[]);
                refused(env, x)
            }
            answer => refused(env, answer),
        }
    }

    fn coordinates(env: &mut JNIEnv, pos: &JObject) -> [i32; 3] {
        ["getX", "getY", "getZ"]
            .map(|name| env.call_method(pos, name, "()I", &[]).unwrap().i().unwrap())
    }

    /// Every count so far, and those of a block position's unknown identity.
    fn block_counts() -> (usize, usize) {
        with(|s| {
            let host = s.backend.host();
            let gaps = host
                .unknown_host_calls()
                .into_iter()
                .find(|(key, _)| key == "bridge: Entity#blockPosition: object identity not known")
                .map_or(0, |(_, count)| count);
            (host.unknown_host_call_count(), gaps)
        })
    }

    /// A counted read keeps its coordinates and the next one still answers. No JVM: the dispatch
    /// alone, whose rule turns the answer of a reference call that counted into a placeholder.
    #[test]
    fn a_block_position_is_answered_and_its_identity_counted() {
        const ENTITY: &str = "net/minecraft/world/entity/Entity";
        let member = |name: &str, descriptor: &str| RouteSpec {
            kind: RouteKind::Virtual,
            member: MethodRef {
                owner: ENTITY.into(),
                name: name.into(),
                descriptor: descriptor.into(),
            },
        };
        let mut state = State::new(StdHost::new(), Facts::default())
            .with_routes([
                member("blockPosition", "()Lnet/minecraft/core/BlockPos;"),
                member("teleportTo", "(DDD)V"),
            ])
            .unwrap();
        state.ensure_models_bound().unwrap();
        let facade = EventFacade {
            players: vec![FacadePlayer {
                uuid: ID,
                name: "Alex".into(),
                level: Some("minecraft:overworld".into()),
                entity_id: Some(7),
                session: 1,
                life: 0,
            }],
            player_block_positions: [(ID, [-1, 64, 7])].into(),
            ..EventFacade::default()
        };
        let firing = EventFiring::new(
            GameEvent::ServerTickEnd,
            facade.into(),
            EventContext::default(),
        );
        state.backend.host().set_game_event_firing(Some(firing));
        let alex = Value::Host(HostRef::new(
            HostKind::GameEntity,
            format!("game/player/{ID:032x}/1.0/7"),
        ));
        let read = Arc::clone(state.route(0).unwrap());
        for reads in 1..=3 {
            let answer = state.backend.dispatch(&read, Some(&alex), &[], &[]);
            let Ok(Value::Host(pos)) = answer else {
                panic!("read {reads} was not answered");
            };
            assert_eq!(pos.key(), "block-pos/-1,64,7");
            assert_eq!(state.backend.host().unknown_host_call_count(), reads);
        }
        // The game never gets this call, so nothing reads past it, and no gap is counted.
        let teleport = Arc::clone(state.route(1).unwrap());
        let to = [Value::Float(0.0), Value::Float(0.0), Value::Float(0.0)];
        let _ = state.backend.dispatch(&teleport, Some(&alex), &to, &[]);
        // Refused, or the placeholder of a counted call: no position either way.
        let after = state.backend.dispatch(&read, Some(&alex), &[], &[]);
        assert!(match &after {
            Ok(value) => placeholder_call(value).is_some(),
            Err(_) => true,
        });
        let calls = state.backend.host().unknown_host_calls();
        let gap = "bridge: Entity#blockPosition: object identity not known";
        assert_eq!(calls.iter().find(|(key, _)| key == gap).unwrap().1, 3);
    }

    fn invisible_to(
        env: &mut JNIEnv,
        target: &JObject,
        viewer: &JObject,
    ) -> jni::errors::Result<bool> {
        let desc = "(Lnet/minecraft/world/entity/player/Player;)Z";
        env.call_method(target, "isInvisibleTo", desc, &[JValue::Object(viewer)])?
            .z()
    }

    /// The same tick with these spectator modes, and no other fact of either player.
    fn set_spectators(modes: &[(u128, Option<bool>)]) {
        let own = |spectator| FacadeVisibility {
            spectator,
            ..FacadeVisibility::default()
        };
        set_two_players(EventFacade {
            player_visibility: modes.iter().map(|(id, mode)| (*id, own(*mode))).collect(),
            ..EventFacade::default()
        });
    }

    fn spectator(env: &mut JNIEnv, player: &JObject) -> jni::errors::Result<bool> {
        env.call_method(player, "isSpectator", "()Z", &[])?.z()
    }

    fn encode<'l>(env: &mut JNIEnv<'l>, kind: HostKind, key: &str, class: &str) -> JObject<'l> {
        let value = Value::Host(HostRef::new(kind, key));
        let desc = format!("L{class};");
        retrying(env, |s, e| s.encode_value(e, value.clone(), &desc)).unwrap()
    }

    /// Whether the call threw (a refusal); the exception is cleared.
    fn refused<T>(env: &mut JNIEnv, answer: jni::errors::Result<T>) -> bool {
        let threw = env.exception_check().unwrap();
        if threw {
            env.exception_clear().unwrap();
        }
        assert_eq!(answer.is_err(), threw);
        threw
    }

    fn name_and_id<'l>(env: &mut JNIEnv<'l>, player: &JObject) -> jni::errors::Result<JObject<'l>> {
        env.call_method(player, "nameAndId", format!("(){NAME_AND_ID_DESC}"), &[])?
            .l()
    }

    fn is_op(env: &mut JNIEnv, list: &JObject, who: &JObject) -> jni::errors::Result<bool> {
        let desc = format!("({NAME_AND_ID_DESC})Z");
        env.call_method(list, "isOp", desc, &[JValue::Object(who)])?
            .z()
    }

    /// The JourneyMap path (`getPlayerList().isOp(player.nameAndId())`) on the pinned shims.
    #[test]
    #[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
    fn operator_check_uses_the_live_players_own_record() {
        let (Ok(shims), Ok(cp)) = (
            std::env::var("DECAF_MODMETA_SHIMS"),
            std::env::var("DECAF_FABRIC_CP"),
        ) else {
            crate::test_skip::skip_missing(
                "operator_check_uses_the_live_players_own_record",
                "needs DECAF_MODMETA_SHIMS and DECAF_FABRIC_CP",
                &["DECAF_REQUIRE_MODMETA"],
            );
            return;
        };
        if std::env::var_os("DECAF_PLAYER_IDENTITY_CHILD").is_none() {
            let name = format!(
                "{}::operator_check_uses_the_live_players_own_record",
                module_path!().split_once("::").unwrap().1
            );
            let output = Command::new(std::env::current_exe().unwrap())
                .args(["--exact", &name, "--include-ignored", "--nocapture"])
                .env("DECAF_PLAYER_IDENTITY_CHILD", "1")
                .output()
                .unwrap();
            let stdout = String::from_utf8_lossy(&output.stdout);
            assert!(
                output.status.success() && stdout.contains("1 passed"),
                "{stdout}\n{}",
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }
        let facts = Facts::read(&format!("{shims}/facts.txt")).unwrap();
        let vm =
            Vm::create(&VmConfig::from_env(&format!("{shims}/shims.jar:{cp}")).unwrap()).unwrap();
        let mut attachment = vm.attach().unwrap();
        // SAFETY: all JNI references remain inside this attachment.
        let mut env = unsafe { attachment.raw_env() };
        let result = scope(&mut env, |env| {
            crate::sandbox::register(env)?;
            let _session = install(State::try_new(StdHost::with_counted_history(), facts)?);
            with(|s| s.start_server(false))?;
            set_firing(1, 0, Some(true));
            let key = |life: &str| format!("game/player/{ID:032x}/{life}/7");
            let player = encode(env, HostKind::GameEntity, &key("1.0"), PLAYER);
            let list = encode(
                env,
                HostKind::GameSingleton,
                "game/player-list",
                PLAYER_LIST,
            );

            // A new, equal record on each call, with the profile's id and name.
            let first = name_and_id(env, &player).unwrap();
            let second = name_and_id(env, &player).unwrap();
            assert!(!env.is_same_object(&first, &second).unwrap());
            let get_uuid = |env: &mut JNIEnv<'_>, player: &JObject| {
                let id = env
                    .call_method(player, "getUUID", "()Ljava/util/UUID;", &[])
                    .unwrap()
                    .l()
                    .unwrap();
                env.new_global_ref(id).unwrap()
            };
            let login = get_uuid(env, &player);
            for (field, desc) in [("id", UUID_DESC), ("name", STRING_DESC)] {
                let a = env.get_field(&first, field, desc).unwrap().l().unwrap();
                let b = env.get_field(&second, field, desc).unwrap().l().unwrap();
                assert!(env.is_same_object(&a, &b).unwrap());
                if field == "id" {
                    assert!(env.is_same_object(&login, &a).unwrap());
                }
            }
            let same = env
                .call_method(
                    &first,
                    "equals",
                    "(Ljava/lang/Object;)Z",
                    &[JValue::Object(&second)],
                )
                .unwrap();
            assert!(same.z().unwrap());
            let text = component_text(env, &first, "id", UUID_DESC).unwrap();
            assert_eq!(text, TEXT);
            for (method, expected) in [
                ("name", "Alex".to_owned()),
                ("toString", format!("NameAndId[id={TEXT}, name=Alex]")),
            ] {
                let answer = env
                    .call_method(&first, method, "()Ljava/lang/String;", &[])
                    .unwrap()
                    .l()
                    .unwrap();
                let answer = JString::from(answer);
                assert_eq!(String::from(env.get_string(&answer).unwrap()), expected);
            }
            assert!(is_op(env, &list, &first).unwrap());

            // The next firing's fact, then a state the game's reads did not settle.
            set_firing(1, 0, Some(false));
            assert!(!is_op(env, &list, &first).unwrap());
            set_firing(1, 0, None);
            let answer = is_op(env, &list, &first);
            assert!(refused(env, answer));

            // The listed player's id under another name is nobody's record.
            set_firing(1, 0, Some(true));
            let id = env.get_field(&first, "id", UUID_DESC).unwrap().l().unwrap();
            let sam = env.new_string("Sam").unwrap();
            let mixed = env
                .new_object(
                    NAME_AND_ID,
                    CTOR,
                    &[JValue::Object(&id), JValue::Object(&sam)],
                )
                .unwrap();
            let answer = is_op(env, &list, &mixed);
            assert!(refused(env, answer));

            // After a respawn the old body still holds the login's profile. After a relog it
            // refuses, while the record a mod kept is a value and still names the player.
            set_firing(1, 1, Some(true));
            let replacement = encode(env, HostKind::GameEntity, &key("1.1"), PLAYER);
            let next_id = get_uuid(env, &replacement);
            assert!(env.is_same_object(&login, &next_id).unwrap());
            let prior = name_and_id(env, &player).unwrap();
            let prior_id = env.get_field(&prior, "id", UUID_DESC).unwrap().l().unwrap();
            assert!(env.is_same_object(&login, &prior_id).unwrap());
            set_firing(2, 0, Some(true));
            let answer = name_and_id(env, &player);
            assert!(refused(env, answer));
            let relogged = encode(env, HostKind::GameEntity, &key("2.0"), PLAYER);
            let new_id = get_uuid(env, &relogged);
            assert!(!env.is_same_object(&login, &new_id).unwrap());
            let fresh = name_and_id(env, &relogged).unwrap();
            let fresh_id = env.get_field(&fresh, "id", UUID_DESC).unwrap().l().unwrap();
            assert!(env.is_same_object(&new_id, &fresh_id).unwrap());
            assert!(is_op(env, &list, &first).unwrap());

            // JourneyMap's next question, `isShiftKeyDown()` of every listed player. The shim
            // declares it on `Entity`, and each object answers its own player's flag.
            let sam = format!("game/player/{SAM:032x}/1.0/8");
            let sam = encode(env, HostKind::GameEntity, &sam, PLAYER);
            let alex = encode(env, HostKind::GameEntity, &key("1.0"), PLAYER);
            for (first, second) in [(true, false), (false, true)] {
                set_shift_keys(&[(ID, first), (SAM, second)]);
                assert_eq!(shift_key(env, &alex).unwrap(), first);
                assert_eq!(shift_key(env, &sam).unwrap(), second);
            }
            // A flag the game did not give refuses, beside one it did. The bridge ends every such
            // read of the listener at a refusal, so the known flag is asked first.
            set_shift_keys(&[(ID, true)]);
            assert!(shift_key(env, &alex).unwrap());
            let answer = shift_key(env, &sam);
            assert!(refused(env, answer));
            // The game never gets this write, refused or counted, so nothing reads past it.
            set_shift_keys(&[(ID, true), (SAM, false)]);
            assert!(shift_key(env, &alex).unwrap());
            let write = env.call_method(&alex, "setShiftKeyDown", "(Z)V", &[JValue::Bool(0)]);
            refused(env, write);
            let answer = shift_key(env, &alex);
            assert!(refused(env, answer));

            // Then `isInvisibleTo(player)`: the target's flag, with the viewer as an argument.
            for (first, second) in [(true, false), (false, true)] {
                set_invisible(&[(ID, first), (SAM, second)]);
                assert_eq!(invisible_to(env, &alex, &sam).unwrap(), first);
                assert_eq!(invisible_to(env, &sam, &alex).unwrap(), second);
                assert_eq!(invisible_to(env, &alex, &alex).unwrap(), first);
            }
            // A viewer the game gave no facts for.
            set_invisible(&[(ID, false)]);
            assert!(!invisible_to(env, &alex, &alex).unwrap());
            let answer = invisible_to(env, &alex, &sam);
            assert!(refused(env, answer));

            // LibWoverStory's `isSpectator()` as a tick ends, on each player's own object.
            for (first, second) in [(true, false), (false, true)] {
                set_spectators(&[(ID, Some(first)), (SAM, Some(second))]);
                assert_eq!(spectator(env, &alex).unwrap(), first);
                assert_eq!(spectator(env, &sam).unwrap(), second);
            }
            // A mode the game did not read, and a player it gave nothing for.
            for modes in [&[(ID, Some(true)), (SAM, None)][..], &[(ID, Some(true))]] {
                set_spectators(modes);
                assert!(spectator(env, &alex).unwrap());
                let answer = spectator(env, &sam);
                assert!(refused(env, answer));
            }
            // Its next one, `blockPosition()`: each player's own coordinates, and one count for
            // each answer, whose identity nobody knows.
            let (counted, gaps) = block_counts();
            set_blocks(&[(ID, [-1, -64, 7]), (SAM, [30, 319, -8])]);
            for (who, expected) in [(&alex, [-1, -64, 7]), (&sam, [30, 319, -8])] {
                let pos = block_position(env, who).unwrap();
                assert!(env.is_instance_of(&pos, BLOCK_POS).unwrap());
                assert_eq!(coordinates(env, &pos), expected);
            }
            assert_eq!(block_counts(), (counted + 2, gaps + 2));
            // A block the game did not give, and one after a write it never got.
            set_blocks(&[(ID, [1, 2, 3])]);
            let answer = block_position(env, &sam);
            assert!(no_block(env, answer));
            set_blocks(&[(ID, [1, 2, 3])]);
            let pos = block_position(env, &alex).unwrap();
            assert_eq!(coordinates(env, &pos), [1, 2, 3]);
            let write = env.call_method(&alex, "setShiftKeyDown", "(Z)V", &[JValue::Bool(0)]);
            refused(env, write);
            let answer = block_position(env, &alex);
            assert!(no_block(env, answer));
            assert_eq!(block_counts().1, gaps + 3);

            // A mod's own task gets no player fact, even one the dispatch thread would.
            set_spectators(&[(ID, Some(true)), (SAM, Some(true))]);
            assert!(spectator(env, &alex).unwrap());
            let session = crate::bridge::active_session_id();
            assert!(crate::bridge::enter_task_window(
                session,
                91,
                vec!["demo".into()],
                "load".into(),
                "worker".into(),
            ));
            let answer = spectator(env, &alex);
            let threw = refused(env, answer);
            crate::bridge::exit_task_window(session, 91).unwrap();
            assert!(threw);
            set_firing(2, 0, Some(true));

            // Outside a firing nothing is read.
            with(|s| s.backend.host().set_game_event_firing(None));
            let answer = name_and_id(env, &relogged);
            assert!(refused(env, answer));
            let answer = is_op(env, &list, &first);
            assert!(refused(env, answer));
            Ok(())
        });
        attachment.detach().unwrap();
        // SAFETY: the test's only attachment is gone.
        unsafe { vm.destroy() }.unwrap();
        result.unwrap();
    }
}

#[test]
fn player_uuid_requires_exact_canonical_host_text() {
    let value = 0xfedcba987654321089abcdef01234567;
    assert!(matches_uuid(value, "fedcba98-7654-3210-89ab-cdef01234567"));
    assert!(!matches_uuid(
        value + 1,
        "fedcba98-7654-3210-89ab-cdef01234567"
    ));
    assert!(!matches_uuid(0, "00000000000000000000000000000000"));
    assert!(!matches_uuid(0, "00000000-0000-0000-0000-00000000000-"));
    assert!(!matches_uuid(0, "00000000/0000-0000-0000-000000000000"));
}

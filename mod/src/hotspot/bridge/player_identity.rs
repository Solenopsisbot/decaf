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

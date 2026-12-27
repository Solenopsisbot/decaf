//! JVM-owned 26.3 `SavedDataType` records: a mod's own `new SavedDataType(id, supplier, codec,
//! dataFixType)`, such as JourneyMap's `PlayerData.TYPE`.
//!
//! 26.3's `SavedDataType` is a final record. Its constructor is `Record.<init>` and four field
//! stores, its accessors read those fields, and `equals`, `hashCode` and `toString` use the id
//! alone, through `Identifier.equals`, `Identifier.hashCode` and `String.valueOf` (bytecode of
//! `26.3.jar`). So the JVM object keeps the mod's own four objects in its real fields. `null`s
//! are stored as the game stores them.
//!
//! No operand crosses to the host, which has no value for a `DataFixTypes` constant. The one
//! stored must be the object the pinned enum's own static field holds.
//!
//! This is the record only. Nothing here reads, makes or writes saved data, and the host is
//! never told of a type, so its own memory-only storage (`facade_saved_data.rs`) knows none:
//! `SavedDataStorage`'s `get`, `set` and `computeIfAbsent` stay unanswered. For the same reason a
//! member this module does not answer, the constructor included, is counted and refused here
//! rather than left to that model.
use super::*;

const OWNER: &str = "net/minecraft/world/level/saveddata/SavedDataType";
const ID_DESC: &str = "Lnet/minecraft/resources/Identifier;";
const OBJECT_DESC: &str = "Ljava/lang/Object;";
const DATA_FIX: &str = "net/minecraft/util/datafix/DataFixTypes";
const DATA_FIX_DESC: &str = "Lnet/minecraft/util/datafix/DataFixTypes;";
const CTOR: &str = "(Lnet/minecraft/resources/Identifier;Ljava/util/function/Supplier;Lcom/mojang/serialization/Codec;Lnet/minecraft/util/datafix/DataFixTypes;)V";
/// The constructor's parameters, in order, and the field each is stored in.
const FIELDS: [(&str, &str); 4] = [
    ("id", ID_DESC),
    ("constructor", "Ljava/util/function/Supplier;"),
    ("codec", "Lcom/mojang/serialization/Codec;"),
    ("dataFixType", DATA_FIX_DESC),
];
/// `Handles::record`: [`CTOR`] stored the fields of this handle generation.
const KIND_SAVED_DATA_TYPE: u8 = 39;

/// A body that calls the id's own members, run with the state released.
pub(crate) enum Call<'l> {
    /// `id.equals(other.id)`.
    Equals { id: JObject<'l>, other: JObject<'l> },
    /// `id.hashCode()`.
    Hash { id: JObject<'l> },
    /// `"SavedDataType[" + String.valueOf(id) + "]"`.
    Text { id: JObject<'l> },
}

impl<'l> Call<'l> {
    pub(super) fn run(self, env: &mut JNIEnv<'l>) -> Result<JObject<'l>, Fail> {
        let before = item_values::counted_total(env)?;
        let answer = match self {
            Self::Equals { id, other } => {
                let same = env
                    .call_method(
                        &id,
                        "equals",
                        "(Ljava/lang/Object;)Z",
                        &[JValue::Object(&other)],
                    )?
                    .z()?;
                env.call_static_method(
                    "java/lang/Boolean",
                    "valueOf",
                    "(Z)Ljava/lang/Boolean;",
                    &[JValue::Bool(same.into())],
                )?
                .l()?
            }
            Self::Hash { id } => {
                let hash = env.call_method(&id, "hashCode", "()I", &[])?.i()?;
                env.call_static_method(
                    "java/lang/Integer",
                    "valueOf",
                    "(I)Ljava/lang/Integer;",
                    &[JValue::Int(hash)],
                )?
                .l()?
            }
            Self::Text { id } => {
                let text: JString = env
                    .call_static_method(
                        "java/lang/String",
                        "valueOf",
                        "(Ljava/lang/Object;)Ljava/lang/String;",
                        &[JValue::Object(&id)],
                    )?
                    .l()?
                    .into();
                if text.is_null() {
                    return Err(Fail::Refuse("a saved data id's text is null".into()));
                }
                let text = string_value(env, &text)?;
                env.new_string(format!("SavedDataType[{text}]"))?.into()
            }
        };
        if item_values::counted_total(env)? != before {
            return Err(Fail::Refuse("a saved data type read a counted call".into()));
        }
        Ok(answer)
    }
}

impl State {
    /// The pinned shim classes, checked once per session (`Carriers.isSavedDataTypeSurface`).
    fn saved_data_surface(&mut self, env: &mut JNIEnv) -> Result<bool, Fail> {
        if let Some(known) = self.item_values.saved_data_surface {
            return Ok(known);
        }
        let known = env
            .call_static_method("decaf/rt/Carriers", "isSavedDataTypeSurface", "()Z", &[])?
            .z()?;
        self.item_values.saved_data_surface = Some(known);
        Ok(known)
    }

    /// Whether `fix` is null, or the very object that the enum's static field of its name holds,
    /// with no selected Mixin that may have stored another there. Mixins on the enum's `update`
    /// (ModernFix, Cardinal Components) do not matter: nothing here says what a constant does.
    fn data_fix_constant(&mut self, env: &mut JNIEnv, fix: &JObject) -> Result<bool, Fail> {
        if fix.is_null() {
            return Ok(true);
        }
        // `Enum.name()` is final: no mod code runs.
        let name: JString = env
            .call_method(fix, "name", "()Ljava/lang/String;", &[])?
            .l()?
            .into();
        if name.is_null() {
            return Ok(false);
        }
        let name = string_value(env, &name)?;
        if !self.facts.class(DATA_FIX).is_some_and(|class| {
            class.is_enum && class.constants().any(|constant| constant == name.as_str())
        }) || !self
            .backend
            .host()
            .game_static_final_kept(DATA_FIX, &name, DATA_FIX_DESC)
        {
            return Ok(false);
        }
        self.require_initialized(DATA_FIX)?;
        let held = env.get_static_field(DATA_FIX, &name, DATA_FIX_DESC)?.l()?;
        Ok(!held.is_null() && env.is_same_object(fix, &held)?)
    }

    /// Whether this module's constructor stored `object`'s fields, in this generation.
    fn owns_saved_data_type(&mut self, env: &mut JNIEnv, object: &JObject) -> Result<bool, Fail> {
        let value = self.decode_value(env, object, OBJECT_DESC)?;
        Ok(java_allocated(&value)
            && self
                .handles
                .id(&value)
                .is_some_and(|id| self.handles.record(id) == KIND_SAVED_DATA_TYPE))
    }

    /// Answers a mod's own `SavedDataType`, or counts and refuses. `None` for another receiver:
    /// a counted call's placeholder names that call on the ordinary path.
    pub(super) fn saved_data_type_answer<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        route: &Route,
        receiver: Option<&Value>,
        recv: &JObject,
        args: Option<&JObjectArray>,
    ) -> Result<Option<Produced<'l>>, Fail> {
        if route.member.owner != OWNER
            || !matches!(route.kind, RouteKind::Virtual | RouteKind::InstanceField)
            || self.backend.host_only
            || !self.facts.pinned_fabric_surface()
            || !self.routes.uses_facts(&self.facts)
        {
            return Ok(None);
        }
        let Some(receiver) = receiver.filter(|value| java_allocated(value)) else {
            return Ok(None);
        };
        let answer = self.saved_data_type_member(env, route, receiver, recv, args)?;
        self.backend.host_calls += 1;
        if answer.is_none() {
            self.backend
                .session()
                .enter()
                .record_unknown_host_call(&route.member)
                .map_err(native_fail)?;
            return Err(Fail::Counted);
        }
        Ok(answer)
    }

    /// `None` when the member is not known to be the pinned record's own.
    fn saved_data_type_member<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        route: &Route,
        receiver: &Value,
        recv: &JObject,
        args: Option<&JObjectArray>,
    ) -> Result<Option<Produced<'l>>, Fail> {
        let name = route.member.name.as_str();
        let desc = route.member.descriptor.as_str();
        if !self.saved_data_surface(env)? || !self.is_instance_of(env, recv, OWNER)? {
            return Ok(None);
        }
        let Some(id) = self
            .handles
            .id(receiver)
            .filter(|id| self.handles.java_origin(*id))
        else {
            return Ok(None);
        };
        // A selected game Mixin that may change the body, or store a field after construction.
        let host = self.backend.host();
        if (route.kind == RouteKind::Virtual && !host.game_method_exact(OWNER, name, desc))
            || !FIELDS
                .iter()
                .all(|&(field, ty)| host.game_final_field_kept(OWNER, field, ty))
        {
            return Ok(None);
        }
        let args = args.filter(|a| !a.is_null());
        let arity = args.map_or(Ok(0), |a| env.get_array_length(a))? as usize;
        let made = self.handles.record(id);
        if route.is_constructor {
            if made != 0 || desc != CTOR || arity != FIELDS.len() {
                return Ok(None);
            }
            let args = args.unwrap();
            let mut values = Vec::with_capacity(FIELDS.len());
            for (i, &(_, ty)) in FIELDS.iter().enumerate() {
                values.push(self.record_operand(env, args, i as i32, ty)?.l()?);
            }
            if !self.data_fix_constant(env, &values[3])? {
                return Ok(None);
            }
            // Everything is checked: a refused call stores nothing.
            for (&(field, ty), value) in FIELDS.iter().zip(&values) {
                env.set_field(recv, field, ty, JValue::Object(value))?;
            }
            self.handles.mark_record(id, KIND_SAVED_DATA_TYPE);
            return Ok(Some(Produced::Value(
                Value::Void,
                Arc::clone(&route.result),
            )));
        }
        if made != KIND_SAVED_DATA_TYPE {
            return Ok(None);
        }
        if arity == 0
            && let Some(&(field, ty)) = FIELDS.iter().find(|&&(field, ty)| {
                field == name
                    && if route.kind == RouteKind::InstanceField {
                        desc == ty
                    } else {
                        desc.strip_prefix("()") == Some(ty)
                    }
            })
        {
            return Ok(Some(item_values::read_field(env, recv, field, ty, route)?));
        }
        if route.kind != RouteKind::Virtual {
            return Ok(None);
        }
        let own = env.get_field(recv, "id", ID_DESC)?.l()?;
        let call = match (name, desc, arity) {
            ("equals", "(Ljava/lang/Object;)Z", 1) => {
                let other = env.get_object_array_element(args.unwrap(), 0)?;
                if other.is_null() {
                    return Ok(Some(Produced::Value(
                        Value::Int(0),
                        Arc::clone(&route.result),
                    )));
                }
                self.refuse_placeholder_object(env, &other, OBJECT_DESC)?;
                if !self.is_instance_of(env, &other, OWNER)? {
                    return Ok(Some(Produced::Value(
                        Value::Int(0),
                        Arc::clone(&route.result),
                    )));
                }
                // A null id throws in 26.3 with a JDK-built message: refused, not imitated.
                if own.is_null() || !self.owns_saved_data_type(env, &other)? {
                    return Ok(None);
                }
                Call::Equals {
                    id: own,
                    other: env.get_field(&other, "id", ID_DESC)?.l()?,
                }
            }
            ("hashCode", "()I", 0) if !own.is_null() => Call::Hash { id: own },
            ("toString", "()Ljava/lang/String;", 0) => Call::Text { id: own },
            _ => return Ok(None),
        };
        Ok(Some(Produced::SavedDataType(call)))
    }
}

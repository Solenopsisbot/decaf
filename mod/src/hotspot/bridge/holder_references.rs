//! JVM-owned 26.3 `Holder$Reference` subclasses: a mod class whose constructor calls
//! `super(Type, HolderOwner, ResourceKey, Object)` (puzzleslib's `LazyHolder` and
//! `StandAloneHolder`, Kiwi's `DeferredHolder`).
//!
//! The 26.3 constructor is `Object.<init>` and four field stores (`javap -c -p` of `26.3.jar`),
//! so the JVM object keeps the mod's own references in its real fields and the base members read
//! them back: identity and `null`s included. The subclass's own overrides are the mod's
//! bytecode, run by HotSpot; only the base bodies are answered here. Where a base body calls
//! `key()` it calls it virtually, so this does too, with the state released.
//!
//! Nothing here says what a registry holds: a reference is bound only once its own constructor
//! or `bindValue` stored a value. A counted placeholder never lands in a field. References the
//! game made (`createStandAlone`, a registry's own) are host values and never reach this module.
//! Tags, components, `unwrap`, `is(TagKey | Holder | Predicate)`, `canSerializeIn`, `toString`
//! and every member not listed stay with the host, which counts them for these receivers. An
//! unanswered mutator also ends the snapshot: later reads are counted too.
use super::*;

const OWNER: &str = "net/minecraft/core/Holder$Reference";
const TYPE_DESC: &str = "Lnet/minecraft/core/Holder$Reference$Type;";
const HOLDER_OWNER_DESC: &str = "Lnet/minecraft/core/HolderOwner;";
const KEY_DESC: &str = "Lnet/minecraft/resources/ResourceKey;";
const COMPONENTS_DESC: &str = "Lnet/minecraft/core/component/DataComponentMap;";
const OBJECT_DESC: &str = "Ljava/lang/Object;";
const CTOR: &str = "(Lnet/minecraft/core/Holder$Reference$Type;Lnet/minecraft/core/HolderOwner;Lnet/minecraft/resources/ResourceKey;Ljava/lang/Object;)V";
const KIND_CLASS: &str = "net/minecraft/core/Holder$Kind";
/// `Handles::record`: the fields of this handle generation were stored by [`CTOR`].
const KIND_REFERENCE: u8 = 30;
/// The constructor's parameters, in order, and the field each is stored in.
const FIELDS: [(&str, &str); 4] = [
    ("type", TYPE_DESC),
    ("owner", HOLDER_OWNER_DESC),
    ("key", KEY_DESC),
    ("value", OBJECT_DESC),
];

/// A piece of an exception message: `StringConcatFactory` prints an object by `String.valueOf`.
pub(crate) enum Part<'l> {
    Text(&'static str),
    Object(JObject<'l>),
}

/// What a base body asks of the reference's virtual `key()`.
pub(crate) enum Keyed<'l> {
    /// `is(ResourceKey)`: `key() == arg`.
    Same(JObject<'l>),
    /// `is(Identifier)`: `key().identifier().equals(arg)`.
    Identifier(JObject<'l>),
    /// `unwrapKey()`: `Optional.of(key())`.
    Unwrap,
}

pub(crate) enum Call<'l> {
    /// The body throws `IllegalStateException`; its message prints the mod's own objects.
    IllegalState(Vec<Part<'l>>),
    Keyed {
        receiver: JObject<'l>,
        ask: Keyed<'l>,
    },
}

/// Refuse an answer built from a call that was counted while it ran.
fn uncounted(env: &mut JNIEnv, before: usize) -> Result<(), Fail> {
    if item_values::counted_total(env)? != before {
        return Err(Fail::Refuse(
            "a holder reference member read a counted call".into(),
        ));
    }
    Ok(())
}

impl<'l> Call<'l> {
    pub(super) fn run(self, env: &mut JNIEnv<'l>) -> Result<JObject<'l>, Fail> {
        let before = item_values::counted_total(env)?;
        let (receiver, ask) = match self {
            Self::IllegalState(parts) => {
                let mut message = String::new();
                for part in parts {
                    match part {
                        Part::Text(text) => message.push_str(text),
                        Part::Object(object) => {
                            let text: JString = env
                                .call_static_method(
                                    "java/lang/String",
                                    "valueOf",
                                    "(Ljava/lang/Object;)Ljava/lang/String;",
                                    &[JValue::Object(&object)],
                                )?
                                .l()?
                                .into();
                            if text.is_null() {
                                // An object's own toString may answer null.
                                message.push_str("null");
                            } else {
                                message.push_str(&string_value(env, &text)?);
                            }
                        }
                    }
                }
                uncounted(env, before)?;
                return Err(Fail::Throw {
                    class: "java/lang/IllegalStateException".into(),
                    message: Some(message),
                });
            }
            Self::Keyed { receiver, ask } => (receiver, ask),
        };
        let key = env
            .call_method(&receiver, "key", format!("(){KEY_DESC}"), &[])?
            .l()?;
        uncounted(env, before)?;
        let hit = match ask {
            Keyed::Same(other) => env.is_same_object(&key, &other)?,
            // The base key() never answers null; an override's would be a
            // NullPointerException whose text the JVM derives from the real body.
            _ if key.is_null() => {
                return Err(Fail::Refuse("a holder reference's key() is null".into()));
            }
            Keyed::Unwrap => {
                return Ok(env
                    .call_static_method(
                        "java/util/Optional",
                        "of",
                        "(Ljava/lang/Object;)Ljava/util/Optional;",
                        &[JValue::Object(&key)],
                    )?
                    .l()?);
            }
            Keyed::Identifier(other) => {
                let id = env
                    .call_method(
                        &key,
                        "identifier",
                        "()Lnet/minecraft/resources/Identifier;",
                        &[],
                    )?
                    .l()?;
                uncounted(env, before)?;
                if id.is_null() {
                    return Err(Fail::Refuse("a holder reference's key has no id".into()));
                }
                let hit = env
                    .call_method(
                        &id,
                        "equals",
                        "(Ljava/lang/Object;)Z",
                        &[JValue::Object(&other)],
                    )?
                    .z()?;
                uncounted(env, before)?;
                hit
            }
        };
        Ok(env
            .call_static_method(
                "java/lang/Boolean",
                "valueOf",
                "(Z)Ljava/lang/Boolean;",
                &[JValue::Bool(hit.into())],
            )?
            .l()?)
    }
}

impl State {
    /// The pinned shim classes, checked once per session (`Carriers.isHolderPlaceholderBase`
    /// pins `Holder`, `Holder$Reference` and `Holder$Direct`).
    fn holder_surface(&mut self, env: &mut JNIEnv) -> Result<bool, Fail> {
        if let Some(known) = self.item_values.holder_surface {
            return Ok(known);
        }
        let known = env
            .call_static_method("decaf/rt/Carriers", "isHolderPlaceholderBase", "()Z", &[])?
            .z()?;
        self.item_values.holder_surface = Some(known);
        Ok(known)
    }

    /// Answers the base members of a mod's own `Holder$Reference`. `None` leaves the call to the
    /// host, which counts it.
    pub(super) fn holder_reference_answer<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        route: &Route,
        receiver: Option<&Value>,
        recv: &JObject,
        args: Option<&JObjectArray>,
    ) -> Result<Option<Produced<'l>>, Fail> {
        let r = &route.member;
        if r.owner != OWNER || route.kind != RouteKind::Virtual {
            return Ok(None);
        }
        let Some(receiver) = receiver else {
            return Ok(None);
        };
        if self.backend.host_only
            || !java_allocated(receiver)
            || !self.facts.pinned_fabric_surface()
            || !self.routes.uses_facts(&self.facts)
            || !self.holder_surface(env)?
            || !self.is_instance_of(env, recv, OWNER)?
        {
            return Ok(None);
        }
        let Some(id) = self
            .handles
            .id(receiver)
            .filter(|id| self.handles.java_origin(*id))
        else {
            return Ok(None);
        };
        let name = r.name.as_str();
        let desc = r.descriptor.as_str();
        let args = args.filter(|a| !a.is_null());
        let arity = args.map_or(Ok(0), |a| env.get_array_length(a))? as usize;
        let made = self.handles.record(id);
        // A selected game Mixin that may change this body leaves the call to the host.
        let exact = self.backend.host().game_method_exact(OWNER, name, desc);
        if route.is_constructor {
            if made != 0 || !exact || desc != CTOR || arity != FIELDS.len() {
                return Ok(None);
            }
            let args = args.unwrap();
            let mut values = Vec::with_capacity(FIELDS.len());
            for (i, &(_, ty)) in FIELDS.iter().enumerate() {
                values.push(self.record_operand(env, args, i as i32, ty)?);
            }
            for (&(field, ty), value) in FIELDS.iter().zip(&values) {
                env.set_field(recv, field, ty, value.borrow())?;
            }
            self.handles.mark_record(id, KIND_REFERENCE);
            self.backend.host_calls += 1;
            return Ok(Some(Produced::Value(
                Value::Void,
                Arc::clone(&route.result),
            )));
        }
        if made != KIND_REFERENCE {
            return Ok(None);
        }
        let flag = |hit: bool| Produced::Value(Value::Int(hit.into()), Arc::clone(&route.result));
        let answer = match (name, desc, arity) {
            ("key", "()Lnet/minecraft/resources/ResourceKey;", 0) if exact => {
                let key = env.get_field(recv, "key", KEY_DESC)?.l()?;
                if key.is_null() {
                    let value = env.get_field(recv, "value", OBJECT_DESC)?.l()?;
                    self.unbound(env, recv, value)?
                } else {
                    Produced::GlobalObject(key)
                }
            }
            ("value", "()Ljava/lang/Object;", 0) if exact => {
                let value = env.get_field(recv, "value", OBJECT_DESC)?.l()?;
                if value.is_null() {
                    let key = env.get_field(recv, "key", KEY_DESC)?.l()?;
                    self.unbound(env, recv, key)?
                } else {
                    Produced::GlobalObject(value)
                }
            }
            ("isBound", "()Z", 0) if exact => {
                let key = env.get_field(recv, "key", KEY_DESC)?.l()?;
                let value = env.get_field(recv, "value", OBJECT_DESC)?.l()?;
                flag(!key.is_null() && !value.is_null())
            }
            ("areComponentsBound", "()Z", 0) if exact => {
                let components = env.get_field(recv, "components", COMPONENTS_DESC)?.l()?;
                flag(!components.is_null())
            }
            ("kind", "()Lnet/minecraft/core/Holder$Kind;", 0) if exact => Produced::Value(
                Value::Ref(Some(format!("enum/{KIND_CLASS}/REFERENCE"))),
                Arc::clone(&route.result),
            ),
            ("is", "(Lnet/minecraft/resources/ResourceKey;)Z", 1) if exact => {
                let other = self.record_operand(env, args.unwrap(), 0, KEY_DESC)?.l()?;
                self.keyed(env, recv, Keyed::Same(other))?
            }
            ("is", "(Lnet/minecraft/resources/Identifier;)Z", 1) if exact => {
                let ty = "Lnet/minecraft/resources/Identifier;";
                let other = self.record_operand(env, args.unwrap(), 0, ty)?.l()?;
                self.keyed(env, recv, Keyed::Identifier(other))?
            }
            ("unwrapKey", "()Ljava/util/Optional;", 0) if exact => {
                self.keyed(env, recv, Keyed::Unwrap)?
            }
            ("bindValue", "(Ljava/lang/Object;)V", 1) if exact => {
                let new = self
                    .record_operand(env, args.unwrap(), 0, OBJECT_DESC)?
                    .l()?;
                let old = env.get_field(recv, "value", OBJECT_DESC)?.l()?;
                let kind = env.get_field(recv, "type", TYPE_DESC)?.l()?;
                // `type == INTRUSIVE`: read the constant's name from the enum object itself.
                let intrusive = !kind.is_null() && {
                    let name: JString = env
                        .call_method(&kind, "name", "()Ljava/lang/String;", &[])?
                        .l()?
                        .into();
                    string_value(env, &name)? == "INTRUSIVE"
                };
                if intrusive && !env.is_same_object(&old, &new)? {
                    let key = env.get_field(recv, "key", KEY_DESC)?.l()?;
                    Produced::HolderReference(Call::IllegalState(vec![
                        Part::Text("Can't change holder "),
                        Part::Object(key),
                        Part::Text(" value: existing="),
                        Part::Object(old),
                        Part::Text(", new="),
                        Part::Object(new),
                    ]))
                } else {
                    env.set_field(recv, "value", OBJECT_DESC, JValue::Object(&new))?;
                    Produced::Value(Value::Void, Arc::clone(&route.result))
                }
            }
            _ => {
                // A counted mutation cannot leave a clean snapshot behind.
                if name.starts_with("bind") {
                    self.handles.mark_record(id, 0);
                }
                return Ok(None);
            }
        };
        self.backend.host_calls += 1;
        Ok(Some(answer))
    }

    /// `key()` and `value()` of a reference without one: `IllegalStateException("Trying to access
    /// unbound value '" + other + "' from registry " + owner)`.
    fn unbound<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        recv: &JObject,
        other: JObject<'l>,
    ) -> Result<Produced<'l>, Fail> {
        let owner = env.get_field(recv, "owner", HOLDER_OWNER_DESC)?.l()?;
        Ok(Produced::HolderReference(Call::IllegalState(vec![
            Part::Text("Trying to access unbound value '"),
            Part::Object(other),
            Part::Text("' from registry "),
            Part::Object(owner),
        ])))
    }

    fn keyed<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        recv: &JObject,
        ask: Keyed<'l>,
    ) -> Result<Produced<'l>, Fail> {
        Ok(Produced::HolderReference(Call::Keyed {
            receiver: env.new_local_ref(recv)?,
            ask,
        }))
    }
}

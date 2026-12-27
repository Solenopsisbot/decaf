//! A FileToIdConverter has two real String fields. Retain them on the
//! Java record itself so that the JVM owns their identity and lifetime.
use super::{
    Answer, Arc, Fail, HostRef, JNIEnv, JObject, JObjectArray, JString, JValue, MINT_REQUEST,
    MethodRef, Produced, Route, RouteKind, State, Upcall, Value, hotspot_api, intern_string,
    null_receiver, object_for_id, placeholder_call, string_value,
};

pub(super) const FILE_TO_ID: &str = "net/minecraft/resources/FileToIdConverter";
pub(super) const DESC: &str = "Lnet/minecraft/resources/FileToIdConverter;";
const STRING: &str = "Ljava/lang/String;";
const CTOR: &str = "(Ljava/lang/String;Ljava/lang/String;)V";

/// Only the original pinned static factory can supply the Java prefix.
/// The ordinary model call, counting and placeholder checks have run.
pub(super) fn factory(route: &Route, answer: &Value) -> bool {
    route.kind == RouteKind::Static
        && route.member.owner == FILE_TO_ID
        && route.member.name == "json"
        && route.member.descriptor
            == "(Ljava/lang/String;)Lnet/minecraft/resources/FileToIdConverter;"
        && matches!(answer, Value::Host(handle) if json_parts(handle))
}

pub(super) fn json_parts(handle: &HostRef) -> bool {
    record_parts(handle) && matches!(handle.file_converter_parts(), Some((_, ".json")))
}

/// A converter that still holds both components its factory or constructor was given.
pub(super) fn record_parts(handle: &HostRef) -> bool {
    !handle.canonical() && handle.file_converter_parts().is_some()
}

/// The record's one public constructor.
pub(super) fn constructor(kind: RouteKind, member: &MethodRef) -> bool {
    kind == RouteKind::Virtual
        && member.owner == FILE_TO_ID
        && member.name == "<init>"
        && member.descriptor == CTOR
}

/// The host's unchecked substring offsets use bytes. They agree
/// with Java's UTF-16 offsets for the resource path alphabet.
fn resource_path(text: &str) -> bool {
    text.bytes().all(|b| {
        b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-' | b'/' | b'.')
    })
}

/// Called only on a fresh object, before adopt or returning it to Java.
/// Keep the factory's String, including a non-interned argument. The
/// checked-in client_reload fixture uses ldc ".json" for the extension.
pub(super) fn initialize(
    env: &mut JNIEnv,
    object: &JObject,
    value: &Value,
    prefix: &JObject,
) -> Result<(), Fail> {
    let Value::Host(handle) = value else {
        return Err(Fail::Refuse("untyped file converter".into()));
    };
    let Some((expected, ".json")) = handle.file_converter_parts() else {
        return Err(Fail::Refuse("wrong file converter components".into()));
    };
    if prefix.is_null() {
        return Err(Fail::Refuse("missing file converter prefix".into()));
    }
    if !env.is_instance_of(prefix, "java/lang/String")?
        || string_value(env, <&JString>::from(prefix))? != expected
    {
        return Err(Fail::Refuse("wrong file converter prefix".into()));
    }
    if !resource_path(expected) {
        return Err(Fail::Refuse(
            "unsupported file converter resource path".into(),
        ));
    }
    let extension = intern_string(env, ".json")?;
    env.set_field(object, "prefix", STRING, JValue::Object(prefix))?;
    env.set_field(object, "extension", STRING, JValue::Object(&extension))?;
    env.delete_local_ref(extension)?;
    Ok(())
}

impl State {
    pub(super) fn check_converter_route(&self, id: i32) -> Result<(), Fail> {
        if !self.facts.pinned_fabric_surface()
            || !self.routes.uses_facts(&self.facts)
            || id as usize >= self.facts.member_count()
        {
            return Err(Fail::Refuse("unverified file converter route".into()));
        }
        Ok(())
    }

    /// `new FileToIdConverter(prefix, extension)`. 26.3's constructor (javap) is `Record.<init>`
    /// and two `putfield`s, so the record keeps the caller's own two strings. This is the shim
    /// constructor itself, before its caller has the object.
    ///
    /// The receiver must be a new instance of the pinned shim, and no selected Mixin may have
    /// code in the constructor. Everything is checked before the first field is set, so a refused
    /// call leaves neither a half-made record nor a linked handle.
    pub(super) fn construct_converter<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        route: &Route,
        object: &JObject,
        args: Option<&JObjectArray>,
    ) -> Result<Produced<'l>, Fail> {
        if object.is_null() {
            return Err(null_receiver());
        }
        let class = env.get_object_class(object)?;
        let audited = env
            .call_static_method(
                "decaf/rt/Carriers",
                "isJsonConverterShim",
                "(Ljava/lang/Class;)Z",
                &[JValue::Object(&class)],
            )?
            .z()?;
        env.delete_local_ref(class)?;
        if !audited {
            return Err(Fail::Refuse("unaudited file converter shim".into()));
        }
        if !self
            .backend
            .host()
            .game_method_exact(FILE_TO_ID, "<init>", CTOR)
        {
            return Err(Fail::Refuse("direct FileToIdConverter construction".into()));
        }
        // A linked record was constructed in this session. One with a field set and no
        // link comes from an earlier session.
        let mut fresh =
            match self.upcall(env, Upcall::Describe, &[JValue::Object(object).as_jni()])? {
                Answer::Long(code) => code == MINT_REQUEST,
                Answer::Object(_) => return Err(Fail::Jni),
            };
        for field in ["prefix", "extension"] {
            let stored = env.get_field(object, field, STRING)?.l()?;
            fresh &= stored.is_null();
            env.delete_local_ref(stored)?;
        }
        if !fresh {
            return Err(Fail::Refuse("file converter reinitialization".into()));
        }
        let args = args
            .filter(|a| !a.is_null())
            .ok_or_else(|| Fail::Refuse("missing file converter arguments".into()))?;
        let prefix = env.get_object_array_element(args, 0)?;
        let extension = env.get_object_array_element(args, 1)?;
        let mut texts = [String::new(), String::new()];
        for (text, (item, name)) in texts
            .iter_mut()
            .zip([(&prefix, "prefix"), (&extension, "extension")])
        {
            *text = match self.decode_value(env, item, STRING)? {
                Value::Ref(Some(_)) if env.is_instance_of(item, "java/lang/String")? => {
                    string_value(env, <&JString>::from(item))?
                }
                Value::Ref(None) => {
                    return Err(Fail::Refuse(format!("missing file converter {name}")));
                }
                value => {
                    return Err(match placeholder_call(&value) {
                        Some(call) => Fail::Placeholder(call),
                        None => Fail::Refuse(format!("wrong file converter {name}")),
                    });
                }
            };
            if !resource_path(text) {
                return Err(Fail::Refuse(
                    "unsupported file converter resource path".into(),
                ));
            }
        }
        let [prefix_text, extension_text] = &texts;
        let value = hotspot_api::file_converter(prefix_text, extension_text);
        env.set_field(object, "prefix", STRING, JValue::Object(&prefix))?;
        env.set_field(object, "extension", STRING, JValue::Object(&extension))?;
        self.adopt(env, object, value)?;
        env.delete_local_ref(prefix)?;
        env.delete_local_ref(extension)?;
        self.backend.host_calls += 1;
        Ok(Produced::Value(Value::Void, Arc::clone(&route.result)))
    }

    /// The model supplies text. Only return a stored JVM reference when
    /// the original, live record and its field agree with that answer.
    pub(super) fn converter_read<'l>(
        &self,
        env: &mut JNIEnv<'l>,
        route: &Route,
        receiver: Option<&Value>,
        answer: &Value,
    ) -> Result<Option<Produced<'l>>, Fail> {
        let name = route.member.name.as_str();
        if !matches!(name, "prefix" | "extension")
            || !matches!(
                (route.kind, route.member.descriptor.as_str()),
                (RouteKind::Virtual, "()Ljava/lang/String;") | (RouteKind::InstanceField, STRING)
            )
        {
            return Ok(None);
        }
        let Value::Ref(Some(text)) = answer else {
            return Ok(None);
        };
        let Some(value @ Value::Host(handle)) = receiver else {
            return Err(Fail::Refuse("untyped file converter receiver".into()));
        };
        let Some(id) = self.handles.id(value).filter(|_| record_parts(handle)) else {
            return Err(Fail::Refuse("unlinked file converter receiver".into()));
        };
        let object = object_for_id(env, id)?;
        if object.is_null() || !env.is_instance_of(&object, FILE_TO_ID)? {
            return Err(Fail::Refuse("stale file converter receiver".into()));
        }
        let stored = env.get_field(&object, name, STRING)?.l()?;
        env.delete_local_ref(object)?;
        if stored.is_null() || string_value(env, <&JString>::from(&stored))? != *text {
            return Err(Fail::Refuse("file converter field mismatch".into()));
        }
        Ok(Some(Produced::GlobalObject(stored)))
    }
}

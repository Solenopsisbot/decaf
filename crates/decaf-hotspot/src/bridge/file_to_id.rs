//! A FileToIdConverter has two real String fields. Retain them on the
//! Java record itself so that the JVM owns their identity and lifetime.
use super::{
    Fail, HostRef, JNIEnv, JObject, JString, JValue, Produced, Route, RouteKind, State, Value,
    intern_string, object_for_id, string_value,
};

pub(super) const FILE_TO_ID: &str = "net/minecraft/resources/FileToIdConverter";
pub(super) const DESC: &str = "Lnet/minecraft/resources/FileToIdConverter;";
const STRING: &str = "Ljava/lang/String;";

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
    !handle.canonical() && matches!(handle.file_converter_parts(), Some((_, ".json")))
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
    // The host's unchecked substring offsets use bytes. They agree
    // with Java's UTF-16 offsets for the resource path alphabet.
    if !expected.bytes().all(|b| {
        b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-' | b'/' | b'.')
    }) {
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
        let Some(id) = self.handles.id(value).filter(|_| json_parts(handle)) else {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bridge::{Facts, Handles, PinPolicy, exact_shim_entry, requires_exact_shim};
    use horizon_native_java::{Host, HostKind, MethodRef, StdHost};

    #[test]
    fn json_converter_requires_original_components_and_distinct_live_origins() {
        let mut host = StdHost::with_counted_history();
        let factory = MethodRef {
            owner: FILE_TO_ID.into(),
            name: "json".into(),
            descriptor: format!("(Ljava/lang/String;){DESC}"),
        };
        let args = [Value::Ref(Some("textures".into()))];
        let first = host.invoke(&factory, &args).unwrap();
        let second = host.invoke(&factory, &args).unwrap();
        let Value::Host(handle) = &first else {
            panic!()
        };
        assert_eq!(handle.kind(), HostKind::FileToIdConverter);
        assert_eq!(handle.file_converter_parts(), Some(("textures", ".json")));
        assert!(json_parts(handle));
        assert!(requires_exact_shim(handle.kind()));
        assert!(matches!(
            exact_shim_entry(FILE_TO_ID).unwrap().pin,
            PinPolicy::ValueObject(_)
        ));
        assert_eq!(first, second);
        let copy = HostRef::new(handle.kind(), handle.key());
        assert_eq!(handle, &copy);
        assert!(!json_parts(&copy));
        let mut handles = Handles::default();
        handles.insert(1, first.clone(), false);
        handles.insert(2, second.clone(), false);
        assert_eq!(handles.id(&first), Some(1));
        assert_eq!(handles.id(&second), Some(2));
        assert_eq!(handles.id(&Value::Host(copy)), None);
        handles.remove(1);
        assert_eq!(handles.id(&first), None);
        assert_eq!(handles.id(&second), Some(2));
        let mut state = State::new(host, Facts::default());
        assert!(state.exact_shim_class(handle).is_none());
        assert!(state.check_converter_route(0).is_err());
        assert_eq!(state.unknown_count(), 0);
    }
}

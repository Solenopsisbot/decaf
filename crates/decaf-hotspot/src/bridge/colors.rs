//! Factory-created ColorCollection records retain *Java* values. In particular
//! two equal strings or two mapped objects need not be the same reference.
//! Initialize the 16 private final fields inside the one audited shim
//! constructor and leave the entire object graph to HotSpot's GC.
use super::*;

const OBJECT: &str = "Ljava/lang/Object;";
const CTOR: &str = concat!(
    "(",
    "Ljava/lang/Object;Ljava/lang/Object;Ljava/lang/Object;Ljava/lang/Object;",
    "Ljava/lang/Object;Ljava/lang/Object;Ljava/lang/Object;Ljava/lang/Object;",
    "Ljava/lang/Object;Ljava/lang/Object;Ljava/lang/Object;Ljava/lang/Object;",
    "Ljava/lang/Object;Ljava/lang/Object;Ljava/lang/Object;Ljava/lang/Object;",
    ")V",
);
const CREATE: &str = "(Ljava/lang/Object;)Lnet/minecraft/world/level/block/ColorCollection;";
const PREFIX: &str = "(Lnet/minecraft/world/level/block/ColorCollection;)Lnet/minecraft/world/level/block/ColorCollection;";
const MAP: &str =
    "(Ljava/util/function/Function;)Lnet/minecraft/world/level/block/ColorCollection;";

pub(crate) enum Call<'l> {
    Dyed(Value, Vec<Value>),
    Repeat(JObject<'l>),
    Prefix(Vec<JObject<'l>>),
    Map(Vec<JObject<'l>>, JObject<'l>),
    ForEach(Vec<JObject<'l>>, JObject<'l>),
}

impl<'l> Call<'l> {
    pub(super) fn run(self, env: &mut JNIEnv<'l>) -> Result<JObject<'l>, Fail> {
        let values = match self {
            Self::Dyed(value, items) => {
                let mut components = Vec::with_capacity(16);
                for item in items {
                    components.push(retrying(env, |state, env| {
                        state.encode_value(env, item.clone(), "Lnet/minecraft/world/item/Item;")
                    })?);
                }
                let args: Vec<_> = components.iter().map(JValue::Object).collect();
                let record = env.new_object(COLOR_COLLECTION, CTOR, &args)?;
                // An initializer needed by the encoding can reenter the getter.
                // Keep its published record if that happened.
                return retrying(env, |state, env| {
                    if let Some(first) = state.existing_dyed_record(env, &value)? {
                        return Ok(first);
                    }
                    let provisional = state.decode_value(env, &record, OBJECT)?;
                    if !state.is_bound_color_record(&provisional) {
                        return Err(Fail::Refuse("unverified dyed item record".into()));
                    }
                    let id = state.adopt(env, &record, value.clone())?;
                    state.pin_for_session(env, id, &record)?;
                    Ok(env.new_local_ref(&record)?)
                });
            }
            Self::Repeat(value) => {
                let args = [JValue::Object(&value); 16];
                return Ok(env.new_object(COLOR_COLLECTION, CTOR, &args)?);
            }
            Self::Prefix(values) => {
                let mut names = Vec::with_capacity(16);
                for ((_, name, _), value) in StdHost::DYE_COMPONENTS.into_iter().zip(values) {
                    let prefix = env.new_string(format!("{name}_"))?;
                    // Keep the original Java UTF-16 code units, including unpaired surrogates.
                    names.push(
                        env.call_method(
                            &prefix,
                            "concat",
                            "(Ljava/lang/String;)Ljava/lang/String;",
                            &[JValue::Object(&value)],
                        )?
                        .l()?,
                    );
                    env.delete_local_ref(prefix)?;
                    env.delete_local_ref(value)?;
                }
                names
            }
            Self::Map(values, function) => {
                let mut mapped = Vec::with_capacity(16);
                for value in values {
                    // Never hold the bridge across apply or retry an earlier callback.
                    let result = env
                        .call_method(
                            &function,
                            "apply",
                            "(Ljava/lang/Object;)Ljava/lang/Object;",
                            &[JValue::Object(&value)],
                        )?
                        .l()?;
                    retrying(env, |state, env| state.color_component(env, &result))?;
                    mapped.push(result);
                    env.delete_local_ref(value)?;
                }
                mapped
            }
            Self::ForEach(values, consumer) => {
                for value in values {
                    env.call_method(
                        &consumer,
                        "accept",
                        "(Ljava/lang/Object;)V",
                        &[JValue::Object(&value)],
                    )?;
                    env.delete_local_ref(value)?;
                }
                return Ok(JObject::null());
            }
        };
        let args: Vec<_> = values.iter().map(JValue::Object).collect();
        Ok(env.new_object(COLOR_COLLECTION, CTOR, &args)?)
    }
}

impl State {
    // A marker is not proof of a record. Require the exact linked object in
    // this installation, including its slot generation. These values may be
    // reused while live but can never go through bare allocation or a static pin.
    pub(super) fn is_bound_color_record(&self, value: &Value) -> bool {
        matches!(value, Value::Host(h) if h.kind() == HostKind::ColorCollection
            && h.key().starts_with("jvm-colors/")
            && self.supports_transfer_api()
            && self.handles.id(value).is_some_and(|id| id > 0
                && h.key() == format!("jvm-colors/{id}") && self.handles.get(id) == Some(value)))
    }

    fn dyed_root(&self, value: &Value) -> Option<i64> {
        let Value::Host(h) = value else {
            return None;
        };
        if h.kind() != HostKind::ColorCollection
            || !matches!(h.key(), "Items.DYED_BUNDLE" | "Items.DYED_SHULKER_BOX")
        {
            return None;
        }
        let id = self.handles.id(value)?;
        (self.session_pins.contains_key(&id) && self.handles.get(id) == Some(value)).then_some(id)
    }

    pub(super) fn existing_dyed_record<'l>(
        &self,
        env: &mut JNIEnv<'l>,
        value: &Value,
    ) -> Result<Option<JObject<'l>>, Fail> {
        let Some(id) = self.dyed_root(value) else {
            return Ok(None);
        };
        Ok(Some(env.new_local_ref(self.session_pins[&id].as_obj())?))
    }

    fn color_component(&mut self, env: &mut JNIEnv, item: &JObject) -> Result<(), Fail> {
        if item.is_null() {
            return Err(Fail::Refuse(
                "unverified null ColorCollection component".into(),
            ));
        }
        let value = self.decode_value(env, item, OBJECT)?;
        Door::Host.refuse_placeholder_arguments(&[value])
    }

    fn color_components<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        receiver: &JObject,
    ) -> Result<Vec<JObject<'l>>, Fail> {
        let mut values = Vec::with_capacity(16);
        for (_, _, field) in StdHost::DYE_COMPONENTS {
            let item = env.get_field(receiver, field, OBJECT)?.l()?;
            self.color_component(env, &item)?;
            values.push(item);
        }
        Ok(values)
    }

    fn construct_colors<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        route: &Route,
        receiver: &Value,
        object: &JObject,
        args: Option<&JObjectArray>,
    ) -> Result<Produced<'l>, Fail> {
        if !java_allocated(receiver)
            || !matches!(receiver, Value::Host(h) if h.class() == Some(COLOR_COLLECTION))
            || !self.is_instance_of(env, object, COLOR_COLLECTION)?
        {
            return Err(Fail::Refuse(
                "ColorCollection constructor needs a fresh receiver".into(),
            ));
        }
        let id = self
            .handles
            .id(receiver)
            .ok_or_else(|| Fail::Refuse("unlinked ColorCollection".into()))?;
        let class = env.get_object_class(object)?;
        if !env
            .call_static_method(
                "decaf/rt/Carriers",
                "isColorCollectionShim",
                "(Ljava/lang/Class;)Z",
                &[JValue::Object(&class)],
            )?
            .z()?
        {
            return Err(Fail::Refuse("unaudited ColorCollection constructor".into()));
        }
        let args = transfer::arguments(env, args, 16)?;
        let mut values = Vec::with_capacity(16);
        for i in 0..16 {
            let value = env.get_object_array_element(args, i)?;
            self.color_component(env, &value)?;
            values.push(value);
        }
        // All arguments have passed validation. This is the shim constructor
        // itself, before the object has been returned to its caller.
        for ((_, _, field), item) in StdHost::DYE_COMPONENTS.into_iter().zip(&values) {
            env.set_field(object, field, OBJECT, JValue::Object(item))?;
        }
        let record = Value::Host(HostRef::new(
            HostKind::ColorCollection,
            format!("jvm-colors/{id}"),
        ));
        self.install_constructor(route, id, &record)?;
        self.backend.host_calls += 1;
        Ok(Produced::Value(Value::Void, Arc::clone(&route.result)))
    }

    pub(super) fn color_answer<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        route: &Route,
        receiver: Option<&Value>,
        recv: &JObject,
        args: Option<&JObjectArray>,
    ) -> Result<Option<Produced<'l>>, Fail> {
        let member = &route.member;
        let name = member.name.as_str();
        let desc = member.descriptor.as_str();
        let call = match (route.kind, name, desc) {
            (RouteKind::Static, "create", CREATE)
            | (RouteKind::Static, "prefixWithColor", PREFIX) => {
                if !recv.is_null() {
                    return Err(Fail::Refuse("static color factory with receiver".into()));
                }
                let args = transfer::arguments(env, args, 1)?;
                let item = env.get_object_array_element(args, 0)?;
                self.color_component(env, &item)?;
                if desc == CREATE {
                    Call::Repeat(item)
                } else {
                    let value = self.decode_value(env, &item, OBJECT)?;
                    if !self.is_bound_color_record(&value) {
                        return Err(Fail::Refuse("unverified prefixWithColor input".into()));
                    }
                    let values = self.color_components(env, &item)?;
                    for value in &values {
                        if !self.is_instance_of(env, value, "java/lang/String")? {
                            return Err(Fail::Refuse(
                                "non-string prefixWithColor component".into(),
                            ));
                        }
                    }
                    Call::Prefix(values)
                }
            }
            (RouteKind::Virtual, "<init>", CTOR) => {
                return self
                    .construct_colors(env, route, receiver.ok_or_else(null_receiver)?, recv, args)
                    .map(Some);
            }
            (RouteKind::Virtual, _, _)
                if receiver.is_some_and(|v| {
                    self.is_bound_color_record(v) || self.dyed_root(v).is_some()
                }) =>
            {
                if desc == "()Ljava/lang/Object;"
                    && StdHost::DYE_COMPONENTS
                        .iter()
                        .any(|&(_, _, field)| field == name)
                {
                    transfer::arguments(env, args, 0)?;
                    let value = env.get_field(recv, name, OBJECT)?.l()?;
                    self.color_component(env, &value)?;
                    self.backend.host_calls += 1;
                    return Ok(Some(Produced::GlobalObject(value)));
                }
                let interface = match (name, desc) {
                    ("map", MAP) => "java/util/function/Function",
                    ("forEach", "(Ljava/util/function/Consumer;)V") => {
                        "java/util/function/Consumer"
                    }
                    _ => return Ok(None),
                };
                let args = transfer::arguments(env, args, 1)?;
                let callback = env.get_object_array_element(args, 0)?;
                if callback.is_null() {
                    return Err(null_receiver());
                }
                self.color_component(env, &callback)?;
                if !self.is_instance_of(env, &callback, interface)? {
                    return Err(Fail::Refuse("wrong ColorCollection callback".into()));
                }
                let values = self.color_components(env, recv)?;
                if desc == MAP {
                    Call::Map(values, callback)
                } else {
                    Call::ForEach(values, callback)
                }
            }
            _ => return Ok(None),
        };
        self.backend.host_calls += 1;
        Ok(Some(Produced::Transfer(transfer::Call::Colors(call))))
    }
}

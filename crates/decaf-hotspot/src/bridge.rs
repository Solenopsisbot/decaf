//! The natives behind `decaf.rt.Bridge`: every shim call lands here and goes to Decaf's own
//! `StdHost`, through the same three doors the interpreter uses (`Runtime::invoke_host_static`,
//! `invoke_host_instance`, `host_static_field` in `horizon-native-java/src/lib.rs`): the
//! allocating model first, then the plain one.
//!
//! Values cross by translation, never by guess:
//!
//! * Java → host: primitives by the descriptor; `String` → `Value::Ref(Some(text))`; boxes →
//!   the interpreter's box values; any other object → the value it already stands for, or, the
//!   first time, the value Decaf would have made for it: a `Class` handle, a lambda's callback
//!   key, a shim enum constant read through the host's own static-field model, or a jar object
//!   `class#n`.
//! * host → Java: by the declared type. The same value always comes back as the same Java
//!   object. A value with no Java form the bridge can build exactly (a host value declared as a
//!   JDK class, an enum value matching none of the enum's constants) is a counted refusal.

use crate::facts::{Facts, split_method};
use horizon_native_java::{
    Boxed, Host, HostKind, HostRef, MethodRef, NativeError, NativeJar, StdHost, Value,
};
use jni::JNIEnv;
use jni::objects::{GlobalRef, JClass, JObject, JObjectArray, JString, JValue};
use jni::sys::{jint, jlong, jobject};
use std::cell::RefCell;
use std::collections::HashMap;

/// Why a call could not be answered.
pub enum Fail {
    /// The bridge cannot translate exactly: counted, and `decaf.rt.Refused` is thrown.
    Refuse(String),
    /// The host's model threw a Java exception: rethrown as that class.
    Throw {
        class: String,
        message: Option<String>,
    },
    /// A JNI error (a Java exception is already pending).
    Jni,
}

impl From<jni::errors::Error> for Fail {
    fn from(_: jni::errors::Error) -> Self {
        Fail::Jni
    }
}

use crate::loader::neoforge::{self, CallResult};

pub struct State {
    pub host: StdHost,
    aliases: HashMap<(usize, String), jint>,
    model_roots: HashMap<String, GlobalRef>,
    neoforge_jar: Option<std::sync::Arc<NativeJar>>,
    pub facts: Facts,
    /// Java id → the value it stands for.
    by_id: HashMap<i64, Value>,
    /// A value's key → the Java object standing for it.
    by_value: HashMap<String, GlobalRef>,
    /// The interpreter's allocation counter, for jar-object keys and allocating models.
    next_object: usize,
    /// Enum constants read so far: (enum, constant) → value.
    enum_values: HashMap<(String, String), Value>,
    /// Lambdas that crossed into the host, with their keys (for the tick bench).
    pub lambdas: Vec<(String, GlobalRef)>,
    pub refusals: Vec<String>,
    constructor_counts: std::collections::BTreeMap<String, usize>,
    pub host_calls: u64,
    /// The interpreter's model layer: a `Runtime` over this empty jar (see `invoke`).
    models: NativeJar,
    /// `DECAF_HOST_ONLY=1`: StdHost's doors alone, as a pure-host adapter would see them.
    host_only: bool,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

/// Clears this thread's JNI global references while its VM attachment is still live.
#[must_use = "hold the bridge installation for the duration of the command"]
pub struct Installation(std::marker::PhantomData<std::rc::Rc<()>>);

impl Drop for Installation {
    fn drop(&mut self) {
        STATE.with(|s| s.borrow_mut().take());
    }
}

pub fn install(state: State) -> Installation {
    STATE.with(|s| *s.borrow_mut() = Some(state));
    Installation(std::marker::PhantomData)
}

pub fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    STATE.with(|s| f(s.borrow_mut().as_mut().expect("bridge state installed")))
}

fn key(value: &Value) -> String {
    format!("{value:?}")
}

impl State {
    pub fn new(host: StdHost, facts: Facts) -> Self {
        Self {
            host,
            aliases: HashMap::new(),
            model_roots: HashMap::new(),
            neoforge_jar: None,
            facts,
            by_id: HashMap::new(),
            by_value: HashMap::new(),
            // Past every number a jar's interpreter run would use, as `game_hooks.rs` does
            // for hook-created objects, so a key here never names another object.
            next_object: 1,
            enum_values: HashMap::new(),
            lambdas: Vec::new(),
            refusals: Vec::new(),
            constructor_counts: Default::default(),
            host_calls: 0,
            models: NativeJar::default(),
            host_only: std::env::var_os("DECAF_HOST_ONLY").is_some(),
        }
    }

    /// H5b: a NeoForge run. Until then every NeoForge hook below stays inert.
    pub fn set_neoforge_jar(&mut self, jar: std::sync::Arc<NativeJar>) {
        self.neoforge_jar = Some(jar);
        // Keep JVM-issued jar objects disjoint from model allocations.
        self.next_object = 1usize.checked_shl(40).unwrap_or(1 << 28);
    }

    pub fn unknown_calls(&self) -> Vec<(String, usize)> {
        let mut counts: std::collections::BTreeMap<_, _> =
            self.host.unknown_host_calls().into_iter().collect();
        for (key, count) in &self.constructor_counts {
            *counts.entry(key.clone()).or_default() += count;
        }
        counts.into_iter().collect()
    }

    pub fn unknown_count(&self) -> usize {
        self.host.unknown_host_call_count() + self.constructor_counts.values().sum::<usize>()
    }

    fn method_ref(&self, member: usize) -> Result<(MethodRef, bool, bool), Fail> {
        let m = self
            .facts
            .members
            .get(member)
            .ok_or_else(|| Fail::Refuse(format!("member {member} not in facts")))?;
        Ok((
            MethodRef {
                owner: m.owner.clone(),
                name: m.name.clone(),
                descriptor: m.desc.clone(),
            },
            m.is_static,
            m.field,
        ))
    }

    // ---- Java → Value ----------------------------------------------------------------------

    fn decode_value(&mut self, env: &mut JNIEnv, obj: &JObject, ty: &str) -> Result<Value, Fail> {
        if obj.is_null() {
            return Ok(Value::Ref(None));
        }
        let class_of = |env: &mut JNIEnv, c: &str| env.is_instance_of(obj, c);
        match ty.as_bytes()[0] {
            b'Z' | b'B' | b'C' | b'S' | b'I' => {
                let i = if class_of(env, "java/lang/Boolean")? {
                    i32::from(env.call_method(obj, "booleanValue", "()Z", &[])?.z()?)
                } else if class_of(env, "java/lang/Character")? {
                    i32::from(env.call_method(obj, "charValue", "()C", &[])?.c()?)
                } else {
                    env.call_method(obj, "intValue", "()I", &[])?.i()?
                };
                return Ok(Value::Int(i));
            }
            b'J' => {
                return Ok(Value::Long(
                    env.call_method(obj, "longValue", "()J", &[])?.j()?,
                ));
            }
            b'F' => {
                let f = env.call_method(obj, "floatValue", "()F", &[])?.f()?;
                return Ok(Value::Float(f64::from(f)));
            }
            b'D' => {
                return Ok(Value::Float(
                    env.call_method(obj, "doubleValue", "()D", &[])?.d()?,
                ));
            }
            _ => {}
        }
        if class_of(env, "java/lang/String")? {
            let s: String = env.get_string(<&JString>::from(obj))?.into();
            return Ok(Value::Ref(Some(s)));
        }
        if class_of(env, "decaf/rt/H")? {
            return self.handle_value(env, obj);
        }
        // A box where the declared type is a reference.
        for (class, getter, sig) in [
            ("java/lang/Integer", "intValue", "()I"),
            ("java/lang/Long", "longValue", "()J"),
            ("java/lang/Double", "doubleValue", "()D"),
            ("java/lang/Float", "floatValue", "()F"),
            ("java/lang/Boolean", "booleanValue", "()Z"),
            ("java/lang/Short", "shortValue", "()S"),
            ("java/lang/Byte", "byteValue", "()B"),
            ("java/lang/Character", "charValue", "()C"),
        ] {
            if class_of(env, class)? {
                let v = env.call_method(obj, getter, sig, &[])?;
                return Ok(match class {
                    "java/lang/Integer" => Value::Boxed(Boxed::Integer(v.i()?)),
                    "java/lang/Long" => Value::Long(v.j()?),
                    "java/lang/Double" => Value::Float(v.d()?),
                    "java/lang/Float" => Value::Boxed(Boxed::Float(v.f()?.to_bits())),
                    "java/lang/Boolean" => Value::Boxed(Boxed::Boolean(v.z()?)),
                    "java/lang/Short" => Value::Boxed(Boxed::Short(v.s()?)),
                    "java/lang/Byte" => Value::Boxed(Boxed::Byte(v.b()?)),
                    _ => Value::Boxed(Boxed::Character(v.c()?)),
                });
            }
        }
        Err(Fail::Refuse(format!(
            "argument of type {ty} is not a bridge value"
        )))
    }

    /// The value a `decaf.rt.H` stands for, minting it on first sight.
    fn handle_value(&mut self, env: &mut JNIEnv, h: &JObject) -> Result<Value, Fail> {
        let id = env.get_field(h, "id", "J")?.j()?;
        if let Some(v) = self.by_id.get(&id) {
            return Ok(v.clone());
        }
        let text = |env: &mut JNIEnv, name: &str| -> Result<Option<String>, Fail> {
            let o = env.get_field(h, name, "Ljava/lang/String;")?.l()?;
            if o.is_null() {
                return Ok(None);
            }
            Ok(Some(env.get_string(<&JString>::from(&o))?.into()))
        };
        let cls = text(env, "cls")?.unwrap_or_default();
        let value = if let Some(name) = text(env, "classLit")? {
            Value::Host(HostRef::new(HostKind::Class, name))
        } else if let Some(lambda) = text(env, "lambda")? {
            // The interpreter's key for this lambda (`callback_marker.rs`); the public token
            // constructor adds the `@indy:` prefix.
            horizon_native_java::callback_test_token(&lambda)
        } else if let (Some(name), true) = (
            text(env, "enumName")?,
            self.facts.classes.get(&cls).is_some_and(|c| c.is_enum),
        ) {
            self.enum_constant(&cls, &name)?
        } else if cls.starts_with('[') {
            // An array: the interpreter's handle (`host_array.rs`), whose elements only the
            // runtime holds. The host stores or compares it; it never reads into it.
            let n = self.next_object;
            self.next_object += 1;
            Value::Host(HostRef::new(HostKind::Array, format!("{cls}#{n}")))
        } else {
            let n = self.next_object;
            self.next_object += 1;
            Value::Host(HostRef::new(HostKind::JarObject, format!("{cls}#{n}")))
        };
        let obj = env
            .call_static_method(
                "decaf/rt/Bridge",
                "object",
                "(J)Ljava/lang/Object;",
                &[JValue::Long(id)],
            )?
            .l()?;
        if let Some(lambda) = text(env, "lambda")? {
            self.lambdas.push((lambda, env.new_global_ref(&obj)?));
        }
        self.bind(env, id, &obj, value.clone())?;
        Ok(value)
    }

    fn bind(&mut self, env: &mut JNIEnv, id: i64, obj: &JObject, value: Value) -> Result<(), Fail> {
        self.by_value.insert(key(&value), env.new_global_ref(obj)?);
        self.by_id.insert(id, value);
        Ok(())
    }

    /// A shim enum's constant as the host models it (its `getstatic`).
    fn enum_constant(&mut self, owner: &str, name: &str) -> Result<Value, Fail> {
        if let Some(v) = self.enum_values.get(&(owner.to_owned(), name.to_owned())) {
            return Ok(v.clone());
        }
        let r = MethodRef {
            owner: owner.to_owned(),
            name: name.to_owned(),
            descriptor: format!("L{owner};"),
        };
        let v = self.static_field(&r)?;
        self.enum_values
            .insert((owner.to_owned(), name.to_owned()), v.clone());
        Ok(v)
    }

    // ---- Value → Java ----------------------------------------------------------------------

    pub(crate) fn encode_value<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        value: Value,
        ty: &str,
    ) -> Result<JObject<'l>, Fail> {
        let int = |env: &mut JNIEnv<'l>, i: i32| -> Result<JObject<'l>, Fail> {
            Ok(env
                .call_static_method(
                    "java/lang/Integer",
                    "valueOf",
                    "(I)Ljava/lang/Integer;",
                    &[JValue::Int(i)],
                )?
                .l()?)
        };
        let value = match value {
            Value::Boxed(b) if ty.len() == 1 => match b {
                Boxed::Boolean(z) => Value::Int(i32::from(z)),
                Boxed::Byte(x) => Value::Int(i32::from(x)),
                Boxed::Short(x) => Value::Int(i32::from(x)),
                Boxed::Character(x) => Value::Int(i32::from(x)),
                Boxed::Integer(x) => Value::Int(x),
                Boxed::Float(bits) => Value::Float(f64::from(f32::from_bits(bits))),
            },
            other => other,
        };
        match (ty, &value) {
            ("V", _) => return Ok(JObject::null()),
            (_, Value::Ref(None)) => return Ok(JObject::null()),
            ("Z" | "B" | "C" | "S" | "I", Value::Int(i)) => return int(env, *i),
            ("J", Value::Long(l)) => {
                return Ok(env
                    .call_static_method(
                        "java/lang/Long",
                        "valueOf",
                        "(J)Ljava/lang/Long;",
                        &[JValue::Long(*l)],
                    )?
                    .l()?);
            }
            ("F" | "D", Value::Float(f)) => {
                return Ok(env
                    .call_static_method(
                        "java/lang/Double",
                        "valueOf",
                        "(D)Ljava/lang/Double;",
                        &[JValue::Double(*f)],
                    )?
                    .l()?);
            }
            (t, v) if t.len() == 1 => return Err(Fail::Refuse(format!("{v:?} as {t}"))),
            ("Ljava/lang/String;" | "Ljava/lang/CharSequence;", Value::Ref(Some(s))) => {
                return Ok(env.new_string(s)?.into());
            }
            ("Ljava/lang/Integer;", Value::Boxed(Boxed::Integer(i))) => return int(env, *i),
            _ => {}
        }
        if let Some(obj) = self.by_value.get(&key(&value)) {
            return Ok(env.new_local_ref(obj.as_obj())?);
        }
        if let Value::Host(h) = &value
            && h.kind() == HostKind::Class
        {
            let name = env.new_string(h.key())?;
            let c = env
                .call_static_method(
                    "decaf/rt/Driver",
                    "classFor",
                    "(Ljava/lang/String;)Ljava/lang/Class;",
                    &[JValue::Object(&name)],
                )?
                .l()?;
            if !c.is_null() {
                return Ok(c);
            }
        }
        if ty == "Ljava/nio/file/Path;"
            && let Value::Host(h) = &value
            && h.kind() == HostKind::Path
        {
            let path = env.new_string(h.key())?;
            let rest = env.new_object_array(0, "java/lang/String", JObject::null())?;
            return Ok(env
                .call_static_method(
                    "java/nio/file/Path",
                    "of",
                    "(Ljava/lang/String;[Ljava/lang/String;)Ljava/nio/file/Path;",
                    &[JValue::Object(&path), JValue::Object(&rest)],
                )?
                .l()?);
        }
        if ty.starts_with('[') {
            return self.host_array(env, &value, ty);
        }
        let declared = ty
            .strip_prefix('L')
            .and_then(|t| t.strip_suffix(';'))
            .unwrap_or(ty);
        if declared == "java/lang/Object"
            && let Value::Ref(Some(s)) = &value
        {
            return Ok(env.new_string(s)?.into());
        }
        // A shim enum: the constant whose host value this is.
        if let Some(shim) = self
            .facts
            .classes
            .get(declared)
            .filter(|c| c.is_enum)
            .cloned()
        {
            for name in &shim.constants {
                if self.enum_constant(declared, name)? == value {
                    let obj = env.get_static_field(declared, name, ty)?.l()?;
                    let id = env
                        .call_static_method(
                            "decaf/rt/Bridge",
                            "adopt",
                            "(Ljava/lang/Object;)J",
                            &[JValue::Object(&obj)],
                        )?
                        .j()?;
                    self.bind(env, id, &obj, value)?;
                    return Ok(obj);
                }
            }
            return Err(Fail::Refuse(format!(
                "{value:?} is none of {declared}'s constants"
            )));
        }
        // The class to allocate: a jar object's own shim class, the declared shim class, or the
        // declared interface's generated `$$Impl`.
        let mut class = None;
        if let Value::Host(h) = &value
            && h.kind() == HostKind::JarObject
            && let Some((c, _)) = h.key().rsplit_once('#')
            && self
                .facts
                .classes
                .get(c)
                .is_some_and(|s| !s.needs_adapter && !s.is_enum)
        {
            class = Some(c.to_owned());
        }
        if class.is_none() {
            class = match self.facts.classes.get(declared) {
                Some(s) if !s.needs_adapter => Some(declared.to_owned()),
                _ => Some(format!("decaf/impl/{declared}$$Impl")),
            };
        }
        let class = class.unwrap_or_default();
        let jclass = match env.find_class(&class) {
            Ok(c) => c,
            Err(_) => {
                env.exception_clear()?;
                return Err(Fail::Refuse(format!(
                    "{value:?} declared {declared}: no shim class"
                )));
            }
        };
        let obj = env.alloc_object(&jclass)?;
        let id = env
            .call_static_method(
                "decaf/rt/Bridge",
                "adopt",
                "(Ljava/lang/Object;)J",
                &[JValue::Object(&obj)],
            )?
            .j()?;
        self.bind(env, id, &obj, value)?;
        Ok(obj)
    }

    /// A host-owned array (`Host::host_array_values`) as a new Java array of the declared
    /// type, element by element. Anything else declared as an array is a refusal.
    fn host_array<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        value: &Value,
        ty: &str,
    ) -> Result<JObject<'l>, Fail> {
        let Some((_, elements)) = self.host.host_array_values(value) else {
            return Err(Fail::Refuse(format!(
                "{value:?} as {ty}: not an array the host holds"
            )));
        };
        let element = &ty[1..];
        if !element.starts_with('L') && !element.starts_with('[') {
            return Err(Fail::Refuse(format!("host array as {ty}")));
        }
        let class = element
            .strip_prefix('L')
            .and_then(|e| e.strip_suffix(';'))
            .unwrap_or(element);
        let arr = env.new_object_array(elements.len() as i32, class, JObject::null())?;
        for (i, v) in elements.into_iter().enumerate() {
            let o = self.encode_value(env, v, element)?;
            env.set_object_array_element(&arr, i as i32, o)?;
        }
        Ok(arr.into())
    }

    // ---- the host's three doors --------------------------------------------------------------

    fn static_field(&mut self, r: &MethodRef) -> Result<Value, Fail> {
        self.host_calls += 1;
        let answer = match self.host.allocating_static_field(r, &mut self.next_object) {
            Some(a) => a,
            None => self.host.get_static(r),
        };
        answer.map_err(native_fail)
    }

    pub(crate) fn invoke(
        &mut self,
        r: &MethodRef,
        receiver: Option<&Value>,
        args: &[Value],
    ) -> Result<Value, Fail> {
        self.host_calls += 1;
        let answer = self.answer(r, receiver, args)?;
        // H2 hook (`retain_for_model`): when the host model keeps the callback it was just
        // handed, the JVM object must outlive this JNI frame. NeoForge only.
        if self.neoforge_jar.is_some()
            && neoforge::holds_callback(r)
            && !(r.name == "sendTo" && answer == Value::Int(0))
            && let Some(callback) = args.last()
        {
            self.retain_for_model(callback);
        }
        Ok(answer)
    }

    fn answer(
        &mut self,
        r: &MethodRef,
        receiver: Option<&Value>,
        args: &[Value],
    ) -> Result<Value, Fail> {
        if let Some(answer) = self
            .host
            .allocating_call(r, receiver, args, &mut self.next_object)
        {
            return answer.map_err(native_fail);
        }
        // The interpreter's model layer: a `Runtime` over an empty jar, so it holds
        // no class body to interpret and every call lands on a game model, the runtime's own
        // (text components, stream codecs, content builders) or the host's. A receiver that
        // is a mod object stays on the host door: the runtime would look for its class.
        let mut jar_object =
            matches!(receiver, Some(Value::Host(h)) if h.kind() == HostKind::JarObject);
        // H5b hooks (NeoForge only). Bus registration uses the jar's own listener validator.
        // An object the JVM allocated from a shim class has no interpreter body, but its
        // state lives in the model runtime (`ModConfigSpec.Builder`), which answers for it.
        // Fabric and H1 runs keep their measured routing.
        if !self.host_only
            && let Some(jar) = &self.neoforge_jar
        {
            if let Some(result) =
                neoforge::register_listener(jar, &mut self.host, r, receiver, args)
            {
                return result.map_err(native_fail);
            }
            jar_object &= !matches!(receiver, Some(Value::Host(h)) if h.kind() == HostKind::JarObject
                && h.key().rsplit_once('#').is_some_and(|(class, _)| self.facts.classes.contains_key(class)));
        }
        match receiver {
            Some(recv) if self.host_only || jar_object => self.host.invoke_instance(r, recv, args),
            None if self.host_only => self.host.invoke(r, args),
            Some(recv) => self.models.invoke_virtual_with_args(
                &r.owner,
                &r.name,
                &r.descriptor,
                recv.clone(),
                args,
                &mut self.host,
            ),
            None => self.models.invoke_static_site_with_args(
                &r.owner,
                &r.name,
                &r.descriptor,
                args,
                &mut self.host,
            ),
        }
        .map_err(native_fail)
    }

    fn args(
        &mut self,
        env: &mut JNIEnv,
        args: &JObjectArray,
        params: &[String],
    ) -> Result<Vec<Value>, Fail> {
        let mut out = Vec::with_capacity(params.len());
        for (i, ty) in params.iter().enumerate() {
            let o = env.get_object_array_element(args, i as i32)?;
            out.push(self.decode_value(env, &o, ty)?);
            env.delete_local_ref(o)?;
        }
        Ok(out)
    }

    pub fn call<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        member: usize,
        recv: &JObject,
        args: &JObjectArray,
    ) -> Result<CallResult<'l>, Fail> {
        let (r, is_static, _) = self.method_ref(member)?;
        let (params, ret) = split_method(&r.descriptor);
        let receiver = if recv.is_null() || is_static {
            None
        } else {
            Some(self.decode_value(env, recv, &format!("L{};", r.owner))?)
        };
        let values = self.args(env, args, &params)?;
        // H5b hook (NeoForge only): an IMC read runs the mod's Java predicate while the
        // bridge is free, so it hands back the rest of the work instead of a value.
        if !self.host_only
            && self.neoforge_jar.is_some()
            && let Some(result) = neoforge::message_read(self, env, &r, &values)?
        {
            return Ok(result);
        }
        let answer = self.invoke(&r, receiver.as_ref(), &values)?;
        self.encode_value(env, answer, &ret)
            .map(CallResult::Returned)
    }

    fn call_named<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        r: MethodRef,
        recv: &JObject,
        args: &JObjectArray,
    ) -> Result<JObject<'l>, Fail> {
        let (params, ret) = split_method(&r.descriptor);
        let receiver = self.decode_value(env, recv, &format!("L{};", r.owner))?;
        let values = self.args(env, args, &params)?;
        let answer = self.invoke(&r, Some(&receiver), &values)?;
        self.encode_value(env, answer, &ret)
    }

    fn get_static<'l>(&mut self, env: &mut JNIEnv<'l>, member: usize) -> Result<JObject<'l>, Fail> {
        let (r, _, _) = self.method_ref(member)?;
        let v = self.static_field(&r)?;
        self.encode_value(env, v, &r.descriptor.clone())
    }

    fn get_field<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        member: usize,
        recv: &JObject,
    ) -> Result<JObject<'l>, Fail> {
        let (r, _, _) = self.method_ref(member)?;
        let receiver = self.decode_value(env, recv, &format!("L{};", r.owner))?;
        self.host_calls += 1;
        let v = self.host.get_field(&receiver, &r).map_err(native_fail)?;
        self.encode_value(env, v, &r.descriptor.clone())
    }

    // H2 integration point. These callbacks can outlive the JNI frame that registered them.
    fn retain_for_model(&mut self, value: &Value) {
        if let Some(object) = self.by_value.get(&key(value)) {
            self.model_roots
                .entry(key(value))
                .or_insert_with(|| object.clone());
        }
    }

    pub fn retained_value(&self, id: i64) -> Result<Value, String> {
        self.by_id
            .get(&id)
            .cloned()
            .ok_or_else(|| format!("JVM object {id} has no bound host value"))
    }

    pub fn retained_object(&self, value: &Value) -> Option<GlobalRef> {
        self.model_roots
            .get(&key(value))
            .or_else(|| self.by_value.get(&key(value)))
            .cloned()
    }

    /// The host value for a Java object handed in by Rust (the tick bench's level).
    pub fn java_for(&mut self, env: &mut JNIEnv<'_>, value: Value, ty: &str) -> Option<GlobalRef> {
        let obj = self.encode_value(env, value, ty).ok()?;
        env.new_global_ref(obj).ok()
    }
}

fn native_fail(e: NativeError) -> Fail {
    match e {
        NativeError::UncaughtException { class, message, .. } => Fail::Throw { class, message },
        other => Fail::Refuse(format!("host: {other}")),
    }
}

/// Turn a failure into the pending Java exception; a refusal is counted.
fn raise(env: &mut JNIEnv, fail: Fail, what: impl FnOnce() -> String) -> jobject {
    match fail {
        Fail::Jni => {}
        Fail::Throw { class, message } => {
            let msg = message.unwrap_or_default();
            if env.throw_new(class.as_str(), &msg).is_err() {
                let _ = env.exception_clear();
                let text = format!("{class}: {msg}");
                let _ = env.throw_new("decaf/rt/Refused", &text);
            }
        }
        Fail::Refuse(reason) => {
            let text = format!("{}: {reason}", what());
            let _ = env.throw_new("decaf/rt/Refused", &text);
        }
    }
    std::ptr::null_mut()
}

fn member_text(member: jint) -> String {
    with(|s| {
        s.facts
            .members
            .get(member as usize)
            .map(|m| format!("{}#{}{}", m.owner, m.name, m.desc))
            .unwrap_or_default()
    })
}

static OUTSIDE_CONTEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

pub fn outside_context_refusals() -> usize {
    OUTSIDE_CONTEXT.load(std::sync::atomic::Ordering::Relaxed)
}

fn dispatch<'l, T: Copy>(
    env: &mut JNIEnv<'l>,
    fallback: T,
    f: impl FnOnce(&mut JNIEnv<'l>) -> T,
) -> T {
    decaf_hotspot::native::boundary(env, fallback, |env| {
        if !STATE
            .try_with(|s| s.try_borrow().is_ok_and(|s| s.is_some()))
            .unwrap_or(false)
        {
            OUTSIDE_CONTEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            eprintln!("Decaf: refused native outside its owning bridge context");
            let _ = env.throw_new(
                "decaf/rt/Refused",
                "no active bridge context on this thread",
            );
            return fallback;
        }
        f(env)
    })
}

pub extern "system" fn call<'l>(
    mut env: JNIEnv<'l>,
    _c: JClass<'l>,
    member: jint,
    recv: JObject<'l>,
    args: JObjectArray<'l>,
) -> jobject {
    dispatch(&mut env, std::ptr::null_mut(), |env| {
        let result = with(|s| s.call(env, member as usize, &recv, &args));
        match result.and_then(|call| match call {
            CallResult::Returned(value) => Ok(value),
            CallResult::ImcRead(read) => read.stream(env),
        }) {
            Ok(o) => o.into_raw(),
            Err(f) => raise(env, f, || member_text(member)),
        }
    })
}

pub extern "system" fn call_named<'l>(
    mut env: JNIEnv<'l>,
    _c: JClass<'l>,
    owner: JString<'l>,
    name: JString<'l>,
    desc: JString<'l>,
    recv: JObject<'l>,
    args: JObjectArray<'l>,
) -> jobject {
    dispatch(&mut env, std::ptr::null_mut(), |env| {
        let r = (|| -> Result<MethodRef, jni::errors::Error> {
            Ok(MethodRef {
                owner: env.get_string(&owner)?.into(),
                name: env.get_string(&name)?.into(),
                descriptor: env.get_string(&desc)?.into(),
            })
        })();
        let Ok(r) = r else {
            return std::ptr::null_mut();
        };
        let text = format!("{}#{}{}", r.owner, r.name, r.descriptor);
        match with(|s| s.call_named(env, r, &recv, &args)) {
            Ok(o) => o.into_raw(),
            Err(f) => raise(env, f, || text),
        }
    })
}

pub extern "system" fn get_static<'l>(
    mut env: JNIEnv<'l>,
    _c: JClass<'l>,
    member: jint,
) -> jobject {
    dispatch(&mut env, std::ptr::null_mut(), |env| {
        match with(|s| s.get_static(env, member as usize)) {
            Ok(o) => o.into_raw(),
            Err(f) => raise(env, f, || member_text(member)),
        }
    })
}

pub extern "system" fn get_field<'l>(
    mut env: JNIEnv<'l>,
    _c: JClass<'l>,
    member: jint,
    recv: JObject<'l>,
) -> jobject {
    dispatch(&mut env, std::ptr::null_mut(), |env| {
        match with(|s| s.get_field(env, member as usize, &recv)) {
            Ok(o) => o.into_raw(),
            Err(f) => raise(env, f, || member_text(member)),
        }
    })
}

/// `Bridge.refuse(what)`: count, and hand back the exception for Java to throw.
pub extern "system" fn refuse<'l>(
    mut env: JNIEnv<'l>,
    _c: JClass<'l>,
    what: JString<'l>,
) -> jobject {
    dispatch(&mut env, std::ptr::null_mut(), |env| {
        let text: String = env.get_string(&what).map(Into::into).unwrap_or_default();
        refusal_exception(env, text)
    })
}

fn refusal_exception(env: &mut JNIEnv, text: String) -> jobject {
    let Ok(msg) = env.new_string(text) else {
        return std::ptr::null_mut();
    };
    env.new_object(
        "decaf/rt/Refused",
        "(Ljava/lang/String;)V",
        &[JValue::Object(&msg)],
    )
    .map(JObject::into_raw)
    .unwrap_or(std::ptr::null_mut())
}

/// An exception constructed in Java can also originate outside a bridge installation.
pub fn log_refusal(text: String) {
    STATE.with(|state| {
        if let Some(state) = state.borrow_mut().as_mut() {
            state.refusals.push(text);
        }
    });
}

pub extern "system" fn alias(
    mut env: JNIEnv,
    _class: JClass,
    declaration: jint,
    owner: JString,
) -> jint {
    dispatch(&mut env, -1, |env| {
        let Ok(owner) = env.get_string(&owner) else {
            return -1;
        };
        let owner: String = owner.into();
        let linked = with(|s| {
            let key = (declaration as usize, owner);
            if let Some(id) = s.aliases.get(&key) {
                return Some(*id);
            }
            let mut member = s.facts.members.get(key.0)?.clone();
            if member.owner == key.1 {
                return Some(declaration);
            }
            let id = jint::try_from(s.facts.members.len()).ok()?;
            member.owner.clone_from(&key.1);
            s.facts.members.push(member);
            s.aliases.insert(key, id);
            Some(id)
        });
        linked.unwrap_or_else(|| {
            raise(
                env,
                Fail::Refuse(format!("invalid symbolic alias for {declaration}")),
                || "alias".into(),
            );
            -1
        })
    })
}

pub extern "system" fn refuse_constructor<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
    member: jint,
    parent: JString<'l>,
) -> jobject {
    dispatch(&mut env, std::ptr::null_mut(), |env| {
        let key = member_text(member);
        let Ok(parent) = env.get_string(&parent) else {
            return std::ptr::null_mut();
        };
        let parent: String = parent.into();
        with(|s| *s.constructor_counts.entry(key.clone()).or_default() += 1);
        refusal_exception(
            env,
            format!("{key}: external superclass constructor {parent}"),
        )
    })
}

/// The crossing benchmarks' natives: nothing, and a little arithmetic on a long.
pub extern "system" fn nop<'l>(mut env: JNIEnv<'l>, _c: JClass<'l>) {
    decaf_hotspot::native::boundary(&mut env, (), |_| ())
}

pub extern "system" fn hot<'l>(mut env: JNIEnv<'l>, _c: JClass<'l>, x: jlong) -> jlong {
    decaf_hotspot::native::boundary(&mut env, 0, |_| x.wrapping_mul(31).wrapping_add(7))
}

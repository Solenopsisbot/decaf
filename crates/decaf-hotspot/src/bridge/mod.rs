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

pub(crate) mod bench;
mod handles;
mod lanes;
mod routes;

use crate::facts::Facts;
use handles::Handles;
use horizon_native_java::{
    Boxed, Host, HostKind, HostRef, MethodRef, NativeError, NativeJar, StdHost, Value,
    optional_present, optional_wrap,
};
use jni::JNIEnv;
use jni::objects::{GlobalRef, JClass, JObject, JObjectArray, JString, JValue};
use jni::sys::{jint, jlong, jobject};
use routes::{Route, Routes};
pub use routes::{RouteKind, RouteSpec};
use std::cell::Cell;
use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

/// Why a call could not be answered.
pub enum Fail {
    Refuse(String),
    /// The host already counted a reference result which must remain opaque.
    Counted,
    Reentrant,
    WrongThread,
    Inactive,
    Throw {
        class: String,
        message: Option<String>,
    },
    Jni,
}

impl From<jni::errors::Error> for Fail {
    fn from(_: jni::errors::Error) -> Self {
        Fail::Jni
    }
}

pub struct State {
    pub backend: Backend,
    facts: Facts,
    routes: Routes,
    handles: Handles,
    next_java_object: usize,
    enum_values: HashMap<(String, String), Value>,
    /// Listener registrations remain roots, since Decaf needs to fire them.
    pub lambdas: Vec<(String, GlobalRef)>,
    pub refusals: Vec<String>,
    constructor_counts: BTreeMap<String, usize>,
}

pub struct Backend {
    pub host: StdHost,
    pub host_calls: u64,
    next_object: usize,
    models: NativeJar,
    pub neoforge_jar: Option<Arc<NativeJar>>,
    host_only: bool,
}

// Java-only identities do not collide with small interpreter allocation serials.
const JAVA_OBJECT_START: usize = (usize::MAX / 2) + 1;

static STATE: Mutex<Option<State>> = Mutex::new(None);
const QUIESCED: u8 = 0;
const STARTING_OR_CLOSING: u8 = 1;
const ACTIVE: u8 = 2;
static LIFECYCLE: AtomicU8 = AtomicU8::new(QUIESCED);
static REENTRANT_REFUSALS: AtomicUsize = AtomicUsize::new(0);
static OUTSIDE_CONTEXT: AtomicUsize = AtomicUsize::new(0);
#[derive(Clone, Copy)]
enum ThreadContext {
    Outside,
    Ready,
    InCall,
}

thread_local! {
    static THREAD_CONTEXT: Cell<ThreadContext> = const { Cell::new(ThreadContext::Outside) };
}

struct RestoreContext(ThreadContext);

impl Drop for RestoreContext {
    fn drop(&mut self) {
        THREAD_CONTEXT.set(self.0);
    }
}

fn with_thread<R>(f: impl FnOnce() -> R) -> R {
    let _context = RestoreContext(THREAD_CONTEXT.replace(ThreadContext::Ready));
    f()
}

fn check_thread() -> Result<(), Fail> {
    match THREAD_CONTEXT.get() {
        ThreadContext::Ready => Ok(()),
        ThreadContext::InCall => Err(Fail::Reentrant),
        ThreadContext::Outside if LIFECYCLE.load(Ordering::Acquire) == ACTIVE => {
            Err(Fail::WrongThread)
        }
        ThreadContext::Outside => Err(Fail::Inactive),
    }
}

fn check_active() -> Result<(), Fail> {
    if LIFECYCLE.load(Ordering::Acquire) == ACTIVE {
        Ok(())
    } else {
        Err(Fail::Inactive)
    }
}

pub fn install(state: State) {
    *STATE.lock().expect("bridge mutex") = Some(state);
    REENTRANT_REFUSALS.store(0, Ordering::Relaxed);
    OUTSIDE_CONTEXT.store(0, Ordering::Relaxed);
    LIFECYCLE.store(ACTIVE, Ordering::Release);
}

pub fn is_quiesced() -> bool {
    LIFECYCLE.load(Ordering::Acquire) == QUIESCED
}

pub fn reentrant_refusals() -> usize {
    REENTRANT_REFUSALS.load(Ordering::Relaxed)
}

pub fn outside_context_refusals() -> usize {
    OUTSIDE_CONTEXT.load(Ordering::Relaxed)
}

fn access<R>(f: impl FnOnce(&mut State) -> Result<R, Fail>) -> Result<R, Fail> {
    check_thread()?;
    THREAD_CONTEXT.set(ThreadContext::InCall);
    let _context = RestoreContext(ThreadContext::Ready);
    with_active_state(f)
}

fn with_active_state<R>(f: impl FnOnce(&mut State) -> Result<R, Fail>) -> Result<R, Fail> {
    let mut state = STATE.lock().map_err(|_| Fail::Jni)?;
    // Check after locking, so a waiter that was queued before shutdown cannot enter.
    check_active()?;
    f(state.as_mut().ok_or(Fail::Inactive)?)
}

pub fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    match access(|s| Ok(f(s))) {
        Ok(value) => value,
        Err(_) => panic!("bridge state is unavailable"),
    }
}

impl State {
    pub fn new(host: StdHost, facts: Facts) -> Result<Self, String> {
        let table = facts.members.iter().map(|m| RouteSpec {
            kind: match (m.field, m.is_static) {
                (false, false) => RouteKind::Virtual,
                (false, true) => RouteKind::Static,
                (true, false) => RouteKind::InstanceField,
                (true, true) => RouteKind::StaticField,
            },
            member: MethodRef {
                owner: m.owner.clone(),
                name: m.name.clone(),
                descriptor: m.desc.clone(),
            },
        });
        let routes = Routes::from_table(table)?;
        Ok(Self {
            backend: Backend {
                host,
                host_calls: 0,
                next_object: 1,
                models: NativeJar::default(),
                neoforge_jar: None,
                host_only: std::env::var_os("DECAF_HOST_ONLY").is_some(),
            },
            facts,
            routes,
            handles: Handles::default(),
            next_java_object: JAVA_OBJECT_START,
            enum_values: HashMap::new(),
            lambdas: Vec::new(),
            refusals: Vec::new(),
            constructor_counts: BTreeMap::new(),
        })
    }

    /// Replace the table before installing a bridge for a different shim generator.
    pub fn with_routes(
        mut self,
        table: impl IntoIterator<Item = RouteSpec>,
    ) -> Result<Self, String> {
        self.routes = Routes::from_table(table)?;
        Ok(self)
    }

    fn route(&self, id: i32) -> Result<&Arc<Route>, Fail> {
        self.routes
            .get(id)
            .ok_or_else(|| Fail::Refuse(format!("invalid route {id}")))
    }

    pub fn unknown_count(&self) -> usize {
        self.backend.host.unknown_host_call_count()
            + self.constructor_counts.values().sum::<usize>()
    }

    pub fn unknown_calls(&self) -> Vec<(String, usize)> {
        let mut counts: BTreeMap<_, _> =
            self.backend.host.unknown_host_calls().into_iter().collect();
        for (site, count) in &self.constructor_counts {
            *counts.entry(site.clone()).or_default() += count;
        }
        counts.into_iter().collect()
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
        let h = env
            .call_static_method(
                "decaf/rt/Bridge",
                "metadata",
                "(Ljava/lang/Object;)Ldecaf/rt/H;",
                &[JValue::Object(obj)],
            )?
            .l()?;
        self.handle_value(env, &h)
    }

    /// The value a `decaf.rt.H` stands for, minting it on first sight.
    fn handle_value(&mut self, env: &mut JNIEnv, h: &JObject) -> Result<Value, Fail> {
        let id = self.link_handle(env, h)?;
        Ok(self.handles.get(id).expect("linked handle").clone())
    }

    fn link_handle(&mut self, env: &mut JNIEnv, h: &JObject) -> Result<i64, Fail> {
        let id = env.get_field(h, "id", "J")?.j()?;
        if self.handles.get(id).is_some() {
            return Ok(id);
        }
        let text = |env: &mut JNIEnv, name: &str| -> Result<Option<String>, Fail> {
            let o = env.get_field(h, name, "Ljava/lang/String;")?.l()?;
            if o.is_null() {
                return Ok(None);
            }
            Ok(Some(env.get_string(<&JString>::from(&o))?.into()))
        };
        let cls = text(env, "cls")?.unwrap_or_default();
        let obj = object_for_id(env, id)?;
        if obj.is_null() {
            return Err(Fail::Refuse("collected handle".into()));
        }
        let value = if cls == "java/lang/String" {
            Value::Ref(Some(string_value(env, <&JString>::from(&obj))?))
        } else if cls == "sun/nio/fs/UnixPath" {
            let text = env
                .call_method(&obj, "toString", "()Ljava/lang/String;", &[])?
                .l()?;
            Value::Host(HostRef::new(
                HostKind::Path,
                string_value(env, <&JString>::from(&text))?,
            ))
        } else if cls == "java/util/Optional" {
            let held = env
                .call_method(
                    &obj,
                    "orElse",
                    "(Ljava/lang/Object;)Ljava/lang/Object;",
                    &[JValue::Object(&JObject::null())],
                )?
                .l()?;
            optional_wrap(self.decode_value(env, &held, "Ljava/lang/Object;")?)
        } else if matches!(
            cls.as_str(),
            "java/lang/Integer"
                | "java/lang/Long"
                | "java/lang/Double"
                | "java/lang/Float"
                | "java/lang/Boolean"
                | "java/lang/Short"
                | "java/lang/Byte"
                | "java/lang/Character"
        ) {
            self.decode_value(env, &obj, "Ljava/lang/Object;")?
        } else if let Some(name) = text(env, "classLit")? {
            Value::Host(HostRef::new(HostKind::Class, name))
        } else if let Some(lambda) = text(env, "lambda")? {
            self.lambdas
                .push((lambda.clone(), env.new_global_ref(&obj)?));
            horizon_native_java::callback_test_token(&lambda)
        } else if let (Some(name), true) = (
            text(env, "enumName")?,
            self.facts.classes.get(&cls).is_some_and(|c| c.is_enum),
        ) {
            self.enum_constant(&cls, &name)?
        } else {
            let n = self.next_java_object;
            self.next_java_object = n
                .checked_add(1)
                .ok_or_else(|| Fail::Refuse("Java handle serial exhausted".into()))?;
            let kind = if cls.starts_with('[') {
                HostKind::Array
            } else {
                HostKind::JarObject
            };
            Value::Host(HostRef::new(kind, format!("{cls}#{n}")))
        };
        self.remember(id, value);
        Ok(id)
    }

    fn adopt(&mut self, env: &mut JNIEnv, obj: &JObject, value: Value) -> Result<i64, Fail> {
        let id = env
            .call_static_method(
                "decaf/rt/Bridge",
                "adopt",
                "(Ljava/lang/Object;)J",
                &[JValue::Object(obj)],
            )?
            .j()?;
        self.remember(id, value);
        Ok(id)
    }

    fn remember(&mut self, id: i64, value: Value) {
        self.backend.host.retain(&value);
        if let Some(previous) = self.handles.insert(id, value) {
            self.backend.host.release(&previous);
        }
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
        let route = RouteSpec {
            kind: RouteKind::StaticField,
            member: r,
        };
        let id = self.routes.link(route).map_err(Fail::Refuse)?;
        let route = Arc::clone(self.route(id)?);
        let v = self.backend.dispatch(&route, None, &[])?;
        self.enum_values
            .insert((owner.to_owned(), name.to_owned()), v.clone());
        Ok(v)
    }

    // ---- Value → Java ----------------------------------------------------------------------

    fn encode_value<'l>(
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
            (
                "Z" | "B" | "C" | "S" | "I" | "Ljava/lang/Object;" | "Ljava/lang/Integer;",
                Value::Int(i),
            ) => return int(env, *i),
            ("J" | "Ljava/lang/Object;" | "Ljava/lang/Long;", Value::Long(l)) => {
                return Ok(env
                    .call_static_method(
                        "java/lang/Long",
                        "valueOf",
                        "(J)Ljava/lang/Long;",
                        &[JValue::Long(*l)],
                    )?
                    .l()?);
            }
            ("F" | "D" | "Ljava/lang/Object;" | "Ljava/lang/Double;", Value::Float(f)) => {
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
            (_, Value::Boxed(b)) => {
                let (class, signature, argument) = match *b {
                    Boxed::Boolean(x) => (
                        "java/lang/Boolean",
                        "(Z)Ljava/lang/Boolean;",
                        JValue::Bool(x.into()),
                    ),
                    Boxed::Byte(x) => ("java/lang/Byte", "(B)Ljava/lang/Byte;", JValue::Byte(x)),
                    Boxed::Short(x) => {
                        ("java/lang/Short", "(S)Ljava/lang/Short;", JValue::Short(x))
                    }
                    Boxed::Character(x) => (
                        "java/lang/Character",
                        "(C)Ljava/lang/Character;",
                        JValue::Char(x),
                    ),
                    Boxed::Integer(x) => (
                        "java/lang/Integer",
                        "(I)Ljava/lang/Integer;",
                        JValue::Int(x),
                    ),
                    Boxed::Float(x) => (
                        "java/lang/Float",
                        "(F)Ljava/lang/Float;",
                        JValue::Float(f32::from_bits(x)),
                    ),
                };
                return Ok(env
                    .call_static_method(class, "valueOf", signature, &[argument])?
                    .l()?);
            }
            _ => {}
        }
        if let Some(id) = self.handles.id(&value) {
            let obj = object_for_id(env, id)?;
            if !obj.is_null() {
                if let (Value::Host(new), Some(Value::Host(old))) = (&value, self.handles.get(id))
                    && new.same_object(old) != Some(true)
                {
                    return Err(Fail::Refuse(format!(
                        "unresolved host identity for {new:?}"
                    )));
                }
                let class = ty
                    .strip_prefix('L')
                    .and_then(|t| t.strip_suffix(';'))
                    .unwrap_or(ty);
                if !env.is_instance_of(&obj, class)? {
                    return Err(Fail::Refuse(format!(
                        "existing handle does not implement {ty}"
                    )));
                }
                return Ok(obj);
            }
        }
        if java_allocated(&value) {
            return Err(Fail::Refuse("Java-origin object is no longer live".into()));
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
        let runtime_class = match &value {
            Value::Host(handle) => {
                if let Some(obj) = self.encode_jdk_value(env, handle, &value)? {
                    if !env.is_instance_of(&obj, declared)? {
                        return Err(Fail::Refuse(format!("{handle:?} does not implement {ty}")));
                    }
                    self.adopt(env, &obj, value)?;
                    return Ok(obj);
                }
                handle
                    .class()
                    .filter(|class| self.facts.classes.contains_key(*class))
                    .or_else(|| {
                        (declared == "java/lang/Object").then_some(())?;
                        handle
                            .declared_types()
                            .iter()
                            .copied()
                            .find(|class| self.facts.classes.contains_key(*class))
                    })
            }
            _ => None,
        };
        let carrier = runtime_class.unwrap_or(declared);
        // A shim enum: the constant whose host value this is.
        if let Some(shim) = self
            .facts
            .classes
            .get(carrier)
            .filter(|c| c.is_enum)
            .cloned()
        {
            for name in &shim.constants {
                let constant = self.enum_constant(carrier, name)?;
                if let (Value::Host(a), Value::Host(b)) = (&value, &constant)
                    && a.same_object(b) == Some(true)
                {
                    let obj = env
                        .get_static_field(carrier, name, format!("L{carrier};"))?
                        .l()?;
                    if !env.is_instance_of(&obj, declared)? {
                        return Err(Fail::Refuse(format!(
                            "{carrier}.{name} does not implement {ty}"
                        )));
                    }
                    self.adopt(env, &obj, value)?;
                    return Ok(obj);
                }
            }
            return Err(Fail::Refuse(format!(
                "{value:?} is none of {declared}'s constants"
            )));
        }
        let class = match self.facts.classes.get(carrier) {
            Some(s) if !s.needs_adapter => carrier.to_owned(),
            _ => format!("decaf/impl/{carrier}$$Impl"),
        };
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
        if !env.is_instance_of(&obj, declared)? {
            return Err(Fail::Refuse(format!("{class} does not implement {ty}")));
        }
        self.adopt(env, &obj, value)?;
        Ok(obj)
    }

    fn encode_jdk_value<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        handle: &HostRef,
        value: &Value,
    ) -> Result<Option<JObject<'l>>, Fail> {
        let object = match handle.kind() {
            HostKind::Class => {
                let name = env.new_string(handle.key())?;
                env.call_static_method(
                    "decaf/rt/Driver",
                    "classFor",
                    "(Ljava/lang/String;)Ljava/lang/Class;",
                    &[JValue::Object(&name)],
                )?
                .l()?
            }
            HostKind::Path => {
                // Same lexical Path carrier as the VFS adapter. It never opens the path.
                let text = env.new_string(handle.key())?;
                let rest = env.new_object_array(0, "java/lang/String", JObject::null())?;
                env.call_static_method(
                    "java/nio/file/Path",
                    "of",
                    "(Ljava/lang/String;[Ljava/lang/String;)Ljava/nio/file/Path;",
                    &[JValue::Object(&text), JValue::Object(&rest)],
                )?
                .l()?
            }
            HostKind::Optional => {
                if handle.key().is_empty() {
                    env.call_static_method(
                        "java/util/Optional",
                        "empty",
                        "()Ljava/util/Optional;",
                        &[],
                    )?
                    .l()?
                } else {
                    let held = optional_present(value)
                        .ok_or_else(|| Fail::Refuse("invalid host Optional payload".into()))?;
                    let item = self.encode_value(env, held, "Ljava/lang/Object;")?;
                    env.call_static_method(
                        "java/util/Optional",
                        "of",
                        "(Ljava/lang/Object;)Ljava/util/Optional;",
                        &[JValue::Object(&item)],
                    )?
                    .l()?
                }
            }
            _ => return Ok(None),
        };
        Ok((!object.is_null()).then_some(object))
    }

    /// A host-owned array (`Host::host_array_values`) as a new Java array of the declared
    /// type, element by element. Anything else declared as an array is a refusal.
    fn host_array<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        value: &Value,
        ty: &str,
    ) -> Result<JObject<'l>, Fail> {
        let Some((_, elements)) = self.backend.host.host_array_values(value) else {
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

    fn boxed_call<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        id: i32,
        kind: Option<RouteKind>,
        recv: &JObject,
        args: Option<&JObjectArray>,
    ) -> Result<JObject<'l>, Fail> {
        let route = Arc::clone(self.route(id)?);
        if kind.is_some_and(|kind| kind != route.kind)
            || (kind.is_none() && !matches!(route.kind, RouteKind::Static | RouteKind::Virtual))
        {
            return Err(Fail::Refuse("route kind does not match the shim".into()));
        }
        let receiver = match route.kind {
            RouteKind::Virtual | RouteKind::InstanceField => {
                if recv.is_null() {
                    return Err(null_receiver());
                }
                Some(self.decode_value(env, recv, "Ljava/lang/Object;")?)
            }
            _ => None,
        };
        if route.shape_union {
            let args = args.ok_or_else(|| Fail::Refuse("missing shape operands".into()))?;
            if env.get_array_length(args)? != 2 {
                return Err(Fail::Refuse("shape union expects two arguments".into()));
            }
            let first = env.get_object_array_element(args, 0)?;
            let first = self.decode_value(env, &first, &route.params[0])?;
            let rest = env.get_object_array_element(args, 1)?;
            let answer = self.shape_union(env, &route, &first, rest)?;
            return self.encode_value(env, answer, &route.result);
        }
        let args = match args {
            Some(args) => self.args(env, args, &route.params)?,
            None => Vec::new(),
        };
        let answer = self.backend.dispatch(&route, receiver.as_ref(), &args)?;
        self.encode_value(env, answer, &route.result)
    }

    /// The host value for a Java object handed in by Rust (the tick bench's level).
    pub fn java_for(&mut self, env: &mut JNIEnv<'_>, value: Value, ty: &str) -> Option<GlobalRef> {
        let obj = self.encode_value(env, value, ty).ok()?;
        env.new_global_ref(obj).ok()
    }

    fn shape_union(
        &mut self,
        env: &mut JNIEnv<'_>,
        route: &Route,
        first: &Value,
        array: JObject<'_>,
    ) -> Result<Value, Fail> {
        if array.is_null() {
            return Err(null_receiver());
        }
        if !env.is_instance_of(&array, &route.params[1])? {
            return Err(Fail::Refuse(
                "shape union varargs have the wrong array type".into(),
            ));
        }
        let array = JObjectArray::from(array);
        let element = &route.params[1][1..];
        let length = env.get_array_length(&array)?;
        let mut rest = Vec::new();
        rest.try_reserve_exact(length as usize)
            .map_err(|_| Fail::Refuse("cannot import shape array".into()))?;
        for index in 0..length {
            let entry = env.get_object_array_element(&array, index)?;
            rest.push(self.decode_value(env, &entry, element)?);
            env.delete_local_ref(entry)?;
        }
        let before = self.backend.host.unknown_host_call_count();
        self.backend.host_calls += 1;
        let answer = self
            .backend
            .host
            .voxel_shape_or_array(&route.member, first, &rest)
            .map_err(native_fail)?;
        if self.backend.host.unknown_host_call_count() != before {
            return Err(Fail::Counted);
        }
        Ok(answer)
    }
}

fn java_allocated(value: &Value) -> bool {
    matches!(value, Value::Host(h) if h.kind() == HostKind::JarObject
        && h.key().rsplit_once('#').and_then(|(_, n)| n.parse::<usize>().ok())
            .is_some_and(|n| n >= JAVA_OBJECT_START))
}

impl Backend {
    fn dispatch(
        &mut self,
        route: &Route,
        receiver: Option<&Value>,
        args: &[Value],
    ) -> Result<Value, Fail> {
        let r = &route.member;
        let before = route
            .reference_result()
            .then(|| self.host.unknown_host_call_count());
        let result = match route.kind {
            RouteKind::StaticField => self.static_field(r),
            RouteKind::InstanceField => {
                self.host_calls += 1;
                self.host
                    .get_field(receiver.ok_or_else(null_receiver)?, r)
                    .map_err(native_fail)
            }
            _ => self.invoke(route, receiver, args),
        };
        // A call that did answer can count a different operation while doing
        // so. Registry.register returns its item even when exporting the
        // item's lore could not be completed.
        if let (Ok(answer), Some(before)) = (&result, before)
            && before != self.host.unknown_host_call_count()
            && !route.returns_registered_object(answer, args)
        {
            return Err(Fail::Counted);
        }
        result
    }

    fn static_field(&mut self, r: &MethodRef) -> Result<Value, Fail> {
        self.host_calls += 1;
        let answer = match self.host.allocating_static_field(r, &mut self.next_object) {
            Some(a) => a,
            None => self.host.get_static(r),
        };
        answer.map_err(native_fail)
    }

    fn invoke(
        &mut self,
        route: &Route,
        receiver: Option<&Value>,
        args: &[Value],
    ) -> Result<Value, Fail> {
        self.host_calls += 1;
        if let Some(recv) = receiver
            && route.direct.accepts(recv, args)
        {
            return self
                .host
                .invoke_linked_instance(&route.member, recv, args)
                .map_err(native_fail);
        }
        let r = route.host_member(receiver);
        if let Some(answer) = self
            .host
            .allocating_call(r, receiver, args, &mut self.next_object)
        {
            return answer.map_err(native_fail);
        }
        if !self.host_only
            && route.neoforge_listener
            && let (Some(jar), Some(recv)) = (&self.neoforge_jar, receiver)
        {
            // Listener classification uses the jar's subscriber annotations and
            // callback signatures. The registration itself stays in StdHost.
            return jar
                .invoke_virtual_with_args(
                    &r.owner,
                    &r.name,
                    &r.descriptor,
                    recv.clone(),
                    args,
                    &mut self.host,
                )
                .map_err(native_fail);
        }
        // The interpreter's model layer: a `Runtime` over an empty jar, so it holds
        // no class body to interpret and every call lands on a game model, the runtime's own
        // (text components, stream codecs, content builders) or the host's. A receiver that
        // is a mod object stays on the host door: the runtime would look for its class.
        let jar_object = !route.config_model && receiver.is_some_and(java_allocated);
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
}
fn null_receiver() -> Fail {
    Fail::Throw {
        class: "java/lang/NullPointerException".into(),
        message: None,
    }
}

fn string_value(env: &JNIEnv, string: &JString) -> Result<String, Fail> {
    let raw = env.get_raw();
    // SAFETY: this JString belongs to env's local frame. The buffer has room
    // for the entire UTF-16 region, including any unpaired surrogate.
    let utf16 = unsafe {
        let get_len = (**raw).GetStringLength.expect("JNI GetStringLength");
        let get_region = (**raw).GetStringRegion.expect("JNI GetStringRegion");
        let len = get_len(raw, string.as_raw());
        let mut buf = vec![0; len as usize];
        get_region(raw, string.as_raw(), 0, len, buf.as_mut_ptr());
        buf
    };
    String::from_utf16(&utf16).map_err(|_| Fail::Refuse("unpaired UTF-16 surrogate".into()))
}

fn object_for_id<'l>(env: &mut JNIEnv<'l>, id: i64) -> Result<JObject<'l>, Fail> {
    Ok(env
        .call_static_method(
            "decaf/rt/Bridge",
            "object",
            "(J)Ljava/lang/Object;",
            &[JValue::Long(id)],
        )?
        .l()?)
}

fn native_fail(e: NativeError) -> Fail {
    match e {
        NativeError::UncaughtException { class, message, .. } => Fail::Throw { class, message },
        other => Fail::Refuse(format!("host: {other}")),
    }
}

/// The state lock drains in-flight JNI work at shutdown. The successful
/// path releases it immediately after producing the answer.
fn native_call<'l, T: Copy>(
    env: &mut JNIEnv<'l>,
    fallback: T,
    site: impl FnOnce(&State) -> String,
    body: impl FnOnce(&mut State, &mut JNIEnv<'l>) -> Result<T, Fail>,
) -> T {
    decaf_hotspot::native::boundary(env, fallback, |env| {
        match access(|state| body(state, env)) {
            Ok(answer) => answer,
            Err(fail) => {
                native_failure(env, fail, site);
                fallback
            }
        }
    })
}

#[cold]
#[inline(never)]
fn native_failure(env: &mut JNIEnv, fail: Fail, site: impl FnOnce(&State) -> String) {
    match fail {
        Fail::Counted | Fail::Throw { .. } | Fail::Refuse(_) => {
            // The call may have failed just before shutdown drained the
            // session. Consult the route and its counts only while admitted.
            if let Err(closed) = access(|state| {
                state.raise(env, fail, site);
                Ok(())
            }) {
                reject(env, closed);
            }
        }
        fail => reject(env, fail),
    }
}

impl State {
    fn raise(&mut self, env: &mut JNIEnv, fail: Fail, site: impl FnOnce(&State) -> String) {
        match fail {
            Fail::Counted => {
                let _ = env.throw_new(
                    "decaf/rt/Refused",
                    format!("counted opaque result: {}", site(self)),
                );
            }
            Fail::Throw { class, message } => {
                let msg = message.unwrap_or_default();
                if env.throw_new(class.as_str(), &msg).is_err() {
                    let _ = env.exception_clear();
                    let text = format!("{class}: {msg}");
                    self.refusals.push(text.clone());
                    let _ = env.throw_new("decaf/rt/Refused", &text);
                }
            }
            Fail::Refuse(reason) => {
                let text = format!("{}: {reason}", site(self));
                self.refusals.push(text.clone());
                let _ = env.throw_new("decaf/rt/Refused", &text);
            }
            fail => reject(env, fail),
        }
    }

    fn member_text(&self, id: jint) -> String {
        self.routes.get(id).map_or_else(
            || format!("route {id}"),
            |r| {
                let r = &r.member;
                format!("{}#{}{}", r.owner, r.name, r.descriptor)
            },
        )
    }
}

fn context_refusal(fail: &Fail) -> Option<&'static str> {
    match fail {
        Fail::Inactive => {
            OUTSIDE_CONTEXT.fetch_add(1, Ordering::Relaxed);
            Some("no active bridge context")
        }
        Fail::WrongThread => {
            OUTSIDE_CONTEXT.fetch_add(1, Ordering::Relaxed);
            Some("no active bridge context on this thread")
        }
        Fail::Reentrant => {
            REENTRANT_REFUSALS.fetch_add(1, Ordering::Relaxed);
            Some("reentrant bridge call")
        }
        _ => None,
    }
}

#[cold]
#[inline(never)]
fn reject(env: &mut JNIEnv, fail: Fail) {
    if let Some(message) = context_refusal(&fail) {
        let _ = env.throw_new("decaf/rt/Refused", message);
    } else if !env.exception_check().unwrap_or(true) {
        let _ = env.throw_new(
            "java/lang/IllegalStateException",
            "bridge JNI operation failed",
        );
    }
}

extern "system" fn call<'l>(
    mut env: JNIEnv<'l>,
    _c: JClass<'l>,
    id: jint,
    recv: JObject<'l>,
    args: JObjectArray<'l>,
) -> jobject {
    native_call(
        &mut env,
        std::ptr::null_mut(),
        |s| s.member_text(id),
        |s, env| {
            s.boxed_call(env, id, None, &recv, Some(&args))
                .map(JObject::into_raw)
        },
    )
}

extern "system" fn link_virtual<'l>(
    mut env: JNIEnv<'l>,
    _c: JClass<'l>,
    owner: JString<'l>,
    name: JString<'l>,
    desc: JString<'l>,
) -> jint {
    native_call(
        &mut env,
        -1,
        |_| "link virtual route".into(),
        |s, env| {
            let member = MethodRef {
                owner: env.get_string(&owner)?.into(),
                name: env.get_string(&name)?.into(),
                descriptor: env.get_string(&desc)?.into(),
            };
            s.routes
                .link(RouteSpec {
                    kind: RouteKind::Virtual,
                    member,
                })
                .map_err(Fail::Refuse)
        },
    )
}

extern "system" fn get_static<'l>(mut env: JNIEnv<'l>, _c: JClass<'l>, id: jint) -> jobject {
    native_call(
        &mut env,
        std::ptr::null_mut(),
        |s| s.member_text(id),
        |s, env| {
            s.boxed_call(
                env,
                id,
                Some(RouteKind::StaticField),
                &JObject::null(),
                None,
            )
            .map(JObject::into_raw)
        },
    )
}

extern "system" fn get_field<'l>(
    mut env: JNIEnv<'l>,
    _c: JClass<'l>,
    id: jint,
    recv: JObject<'l>,
) -> jobject {
    native_call(
        &mut env,
        std::ptr::null_mut(),
        |s| s.member_text(id),
        |s, env| {
            s.boxed_call(env, id, Some(RouteKind::InstanceField), &recv, None)
                .map(JObject::into_raw)
        },
    )
}

extern "system" fn link_handle<'l>(mut env: JNIEnv<'l>, _c: JClass<'l>, h: JObject<'l>) -> jlong {
    native_call(
        &mut env,
        0,
        |_| "link handle".into(),
        |s, env| s.link_handle(env, &h),
    )
}

extern "system" fn release(mut env: JNIEnv, class: JClass, id: jlong) {
    decaf_hotspot::native::boundary(&mut env, (), |env| {
        let result = (|| {
            check_active()?;
            // The Java-owned reaper has cleanup access only. Ordinary Java
            // threads cannot claim that access or enter the host dispatcher.
            if !env
                .call_static_method(&class, "isReaper", "()Z", &[])?
                .z()?
            {
                return Err(Fail::WrongThread);
            }
            with_active_state(|s| {
                if let Some(value) = s.handles.remove(id) {
                    s.backend.host.release(&value);
                }
                Ok(())
            })
        })();
        if let Err(fail) = result {
            reject(env, fail);
        }
    });
}

/// `Bridge.refuse(what)`: count, and hand back the exception for Java to throw.
extern "system" fn refuse<'l>(mut env: JNIEnv<'l>, _c: JClass<'l>, what: JString<'l>) -> jobject {
    native_call(
        &mut env,
        std::ptr::null_mut(),
        |_| "refuse".into(),
        |s, env| {
            let text: String = env.get_string(&what)?.into();
            refusal_object(s, env, text)
        },
    )
}

fn refusal_object(state: &mut State, env: &mut JNIEnv, text: String) -> Result<jobject, Fail> {
    let message = env.new_string(&text)?;
    state.refusals.push(text);
    Ok(env
        .new_object(
            "decaf/rt/Refused",
            "(Ljava/lang/String;)V",
            &[JValue::Object(&message)],
        )?
        .into_raw())
}

extern "system" fn alias(
    mut env: JNIEnv,
    _class: JClass,
    declaration: jint,
    owner: JString,
) -> jint {
    native_call(
        &mut env,
        -1,
        |s| s.member_text(declaration),
        |s, env| {
            let owner: String = env.get_string(&owner)?.into();
            let route = s.route(declaration)?;
            if route.member.owner == owner {
                return Ok(declaration);
            }
            let spec = RouteSpec {
                kind: route.kind,
                member: MethodRef {
                    owner,
                    ..route.member.clone()
                },
            };
            s.routes.link(spec).map_err(Fail::Refuse)
        },
    )
}

extern "system" fn refuse_constructor(
    mut env: JNIEnv,
    _class: JClass,
    id: jint,
    parent: JString,
) -> jobject {
    native_call(
        &mut env,
        std::ptr::null_mut(),
        |s| s.member_text(id),
        |s, env| {
            if s.route(id)?.member.name != "<init>" {
                return Err(Fail::Refuse(
                    "external superclass diagnostic requires a constructor route".into(),
                ));
            }
            let parent: String = env.get_string(&parent)?.into();
            let site = s.member_text(id);
            *s.constructor_counts.entry(site.clone()).or_default() += 1;
            refusal_object(
                s,
                env,
                format!("{site}: external superclass constructor {parent}"),
            )
        },
    )
}

fn crossing<'l, T: Copy>(env: &mut JNIEnv<'l>, fallback: T, run: impl FnOnce() -> T) -> T {
    decaf_hotspot::native::boundary(env, fallback, |env| {
        if let Err(fail) = check_thread().and_then(|()| check_active()) {
            reject(env, fail);
            return fallback;
        }
        run()
    })
}

/// The crossing benchmarks' natives never retain JNI state.
extern "system" fn nop(mut env: JNIEnv, _c: JClass) {
    crossing(&mut env, (), || ());
}

extern "system" fn hot(mut env: JNIEnv, _c: JClass, x: jlong) -> jlong {
    crossing(&mut env, 0, || x.wrapping_mul(31).wrapping_add(7))
}

/// Run one bridge session while its owner thread is attached to HotSpot.
pub fn scope<'l, T>(
    env: &mut JNIEnv<'l>,
    run: impl FnOnce(&mut JNIEnv<'l>) -> Result<T, String>,
) -> Result<T, String> {
    let class = env
        .find_class("decaf/rt/Bridge")
        .map_err(|e| format!("{e}: {}", crate::java_error(env)))?;
    LIFECYCLE
        .compare_exchange(
            QUIESCED,
            STARTING_OR_CLOSING,
            Ordering::AcqRel,
            Ordering::Acquire,
        )
        .map_err(|_| "bridge already has a session".to_owned())?;
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        register(env, &class)?;
        with_thread(|| run(env))
    }));

    LIFECYCLE.store(STARTING_OR_CLOSING, Ordering::Release);
    let state = STATE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take();
    // Drop the slab and its global JNI roots on this attachment before
    // joining the Java reaper. Joining while holding STATE would deadlock
    // if the reaper were queued in its last release native.
    drop(state);
    let pending = env
        .exception_check()
        .unwrap_or(false)
        .then(|| crate::java_error(env));
    let stopped = env
        .call_static_method(&class, "shutdown", "()V", &[])
        .map_err(|e| format!("bridge shutdown: {e}: {}", crate::java_error(env)));
    if stopped.is_ok() {
        LIFECYCLE.store(QUIESCED, Ordering::Release);
    }
    let result = match result {
        Ok(result) => result,
        Err(payload) => std::panic::resume_unwind(payload),
    };
    stopped?;
    if let Some(error) = pending
        && result.is_ok()
    {
        return Err(error);
    }
    result
}

fn native(name: &str, sig: &str, fn_ptr: *mut std::ffi::c_void) -> jni::NativeMethod {
    jni::NativeMethod {
        name: name.into(),
        sig: sig.into(),
        fn_ptr,
    }
}

fn register(env: &mut JNIEnv, class: &JClass) -> Result<(), String> {
    let mut methods = vec![
        native(
            "call",
            "(ILjava/lang/Object;[Ljava/lang/Object;)Ljava/lang/Object;",
            call as *mut std::ffi::c_void,
        ),
        native(
            "linkVirtual",
            "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)I",
            link_virtual as *mut std::ffi::c_void,
        ),
        native(
            "getStatic",
            "(I)Ljava/lang/Object;",
            get_static as *mut std::ffi::c_void,
        ),
        native(
            "getField",
            "(ILjava/lang/Object;)Ljava/lang/Object;",
            get_field as *mut std::ffi::c_void,
        ),
        native(
            "refuse",
            "(Ljava/lang/String;)Ljava/lang/RuntimeException;",
            refuse as *mut std::ffi::c_void,
        ),
        native(
            "alias",
            "(ILjava/lang/String;)I",
            alias as *mut std::ffi::c_void,
        ),
        native(
            "refuseConstructor",
            "(ILjava/lang/String;)Ljava/lang/RuntimeException;",
            refuse_constructor as *mut std::ffi::c_void,
        ),
        native(
            "bindHandle",
            "(Ldecaf/rt/H;)J",
            link_handle as *mut std::ffi::c_void,
        ),
        native("release", "(J)V", release as *mut std::ffi::c_void),
        native("nop", "()V", nop as *mut std::ffi::c_void),
        native("hot", "(J)J", hot as *mut std::ffi::c_void),
    ];
    methods.extend(lanes::natives());
    env.register_native_methods(class, &methods)
        .map_err(|e| format!("RegisterNatives: {e}"))
}

//! What mod code is answered off the dispatch thread (`WorkerAnswers.java`, and
//! `docs/hotspot/threads.md`, "Answers off the dispatch thread").
//!
//! Each answer is fixed before the asking thread exists, so no order of the threads changes one:
//! the launch's `FabricLoader` object, whether a mod is loaded, its container, metadata and version,
//! and the pinned game's version name. Dispatch makes those Java objects before any mod code runs.
//! A new `Identifier` is made on the asking thread, from its text alone.
//!
//! A native here reads the state and makes JNI references only: under the state lock it runs no
//! Java, loads no class and waits for no monitor (`threads.md` §7.3). When there is no answer the
//! call goes on to the refusal it always had.
use super::*;
use horizon_native_java::IDENTIFIER_FACTORIES;

const LOADER: &str = "net/fabricmc/loader/api/FabricLoader";
const LOADER_DESC: &str = "Lnet/fabricmc/loader/api/FabricLoader;";

/// The installed session's route for `FabricLoader.getInstance()`.
static LOADER_ROUTE: AtomicI32 = AtomicI32::new(NO_ROUTE);

/// The questions about the mod list whose stubs are the loader object's own class, with whether
/// each is `getModContainer`. A loader that crosses as a carrier asks through
/// `WorkerAnswers.named` instead.
const LOADER_MEMBERS: [(bool, &str, &str); 2] = [
    (false, "isModLoaded", "(Ljava/lang/String;)Z"),
    (
        true,
        "getModContainer",
        "(Ljava/lang/String;)Ljava/util/Optional;",
    ),
];

/// The installed session's routes for [`LOADER_MEMBERS`].
static LOADER_MEMBER_ROUTES: [AtomicI32; LOADER_MEMBERS.len()] =
    [const { AtomicI32::new(NO_ROUTE) }; LOADER_MEMBERS.len()];

/// The getters on a mod's objects, each with the operation `WorkerAnswers.member` knows it by. A
/// container, a metadata and a version cross as these classes, whose stubs call the bridge.
const MEMBERS: [(jint, &str, &str, &str); 6] = [
    (
        METADATA,
        CONTAINER,
        "getMetadata",
        "()Lnet/fabricmc/loader/api/metadata/ModMetadata;",
    ),
    (
        METADATA,
        CONTAINER,
        "getMetadata",
        "()Lnet/fabricmc/loader/impl/metadata/LoaderModMetadata;",
    ),
    (
        VERSION,
        "net/fabricmc/loader/impl/metadata/V1ModMetadata",
        "getVersion",
        GET_VERSION,
    ),
    (
        VERSION,
        "net/fabricmc/loader/impl/discovery/BuiltinMetadataWrapper",
        "getVersion",
        GET_VERSION,
    ),
    (
        TEXT,
        "net/fabricmc/loader/impl/util/version/SemanticVersionImpl",
        "getFriendlyString",
        GET_TEXT,
    ),
    (
        TEXT,
        "net/fabricmc/loader/impl/util/version/StringVersion",
        "getFriendlyString",
        GET_TEXT,
    ),
];
const IDENTIFIER: &str = "net/minecraft/resources/Identifier";
const CONTAINER: &str = "net/fabricmc/loader/impl/ModContainerImpl";
const GET_VERSION: &str = "()Lnet/fabricmc/loader/api/Version;";
const GET_TEXT: &str = "()Ljava/lang/String;";
const METADATA: jint = 0;
const VERSION: jint = 1;
const TEXT: jint = 2;

/// The installed session's routes for [`MEMBERS`].
static MEMBER_ROUTES: [AtomicI32; MEMBERS.len()] =
    [const { AtomicI32::new(NO_ROUTE) }; MEMBERS.len()];

/// The installed session's routes for [`IDENTIFIER_FACTORIES`].
static FACTORY_ROUTES: [AtomicI32; IDENTIFIER_FACTORIES.len()] =
    [const { AtomicI32::new(NO_ROUTE) }; IDENTIFIER_FACTORIES.len()];

pub(super) fn install(state: &State) {
    let route = |owner, name, descriptor: &str| {
        let route = state.routes.declared(owner, name, descriptor);
        route.unwrap_or(NO_ROUTE)
    };
    let loader = route(LOADER, "getInstance", &format!("(){LOADER_DESC}"));
    LOADER_ROUTE.store(loader, Ordering::Release);
    for (slot, (_, name, descriptor)) in LOADER_MEMBER_ROUTES.iter().zip(LOADER_MEMBERS) {
        let owner = crate::loader::exact::LOADER_IMPL;
        slot.store(route(owner, name, descriptor), Ordering::Release);
    }
    for (slot, (_, owner, name, descriptor)) in MEMBER_ROUTES.iter().zip(MEMBERS) {
        slot.store(route(owner, name, descriptor), Ordering::Release);
    }
    for (slot, (name, descriptor)) in FACTORY_ROUTES.iter().zip(IDENTIFIER_FACTORIES) {
        slot.store(route(IDENTIFIER, name, descriptor), Ordering::Release);
    }
}

/// Whether this is a mod thread or a task window.
fn off_dispatch() -> bool {
    THREAD_CONTEXT.get() == ThreadContext::Outside || in_task_window()
}

/// Call `id` on `recv` from a thread without a dispatch context: what the native returns, or
/// `None` to go on to the ordinary call.
pub(super) fn answer(
    env: &mut JNIEnv,
    id: jint,
    recv: &JObject,
    args: &JObjectArray,
) -> Option<jobject> {
    if !off_dispatch() || id == NO_ROUTE {
        return None;
    }
    let answer = if recv.is_null() {
        let factory = FACTORY_ROUTES
            .iter()
            .position(|route| id == route.load(Ordering::Acquire));
        match factory {
            Some(at) => identifier(env, id, at, args),
            None => (id == LOADER_ROUTE.load(Ordering::Acquire)).then(|| loader(env))?,
        }
    } else if let Some(at) = LOADER_MEMBER_ROUTES
        .iter()
        .position(|route| id == route.load(Ordering::Acquire))
    {
        of_loader(env, LOADER_MEMBERS[at].0, recv, args)
    } else {
        let at = MEMBER_ROUTES
            .iter()
            .position(|route| id == route.load(Ordering::Acquire))?;
        member(env, MEMBERS[at].0, recv)
    };
    (!answer.is_null() || env.exception_check().unwrap_or(true)).then_some(answer)
}

/// The `Identifier` a factory makes of valid text, or null. Its validation reads nothing but the
/// text and each call makes a new object, so no other thread can tell when it ran. Text that
/// throws, or that `tryParse` answers with null, keeps the refusal.
///
/// The object is made between two reads of the state, not under it: only this thread has it until
/// the call returns, so nothing can ask for its value before the second one records it.
fn identifier(env: &mut JNIEnv, route_id: jint, at: usize, args: &JObjectArray) -> jobject {
    worker_boundary(env, std::ptr::null_mut(), |env| {
        make_identifier(env, route_id, at, args).unwrap_or(std::ptr::null_mut())
    })
}

fn make_identifier(
    env: &mut JNIEnv,
    route_id: jint,
    at: usize,
    args: &JObjectArray,
) -> Option<jobject> {
    let mut text = Vec::new();
    for index in 0..env.get_array_length(args).ok()? {
        let string = JString::from(env.get_object_array_element(args, index).ok()?);
        if string.is_null() {
            return None;
        }
        text.push(String::from(env.get_string(&string).ok()?));
    }
    let text: Vec<&str> = text.iter().map(String::as_str).collect();
    let value = ask(|state| {
        if !state.admits_worker_route(route_id) {
            return Ok(None);
        }
        let Some(value) = state.backend.host().exact_identifier(at, &text) else {
            return Ok(None);
        };
        let exact =
            matches!(&value, Value::Host(h) if state.exact_shim_class(h) == Some(IDENTIFIER));
        Ok(exact.then_some(value))
    })?;
    // The caller is the class's own static method, so this starts no initializer.
    let made = env.alloc_object(IDENTIFIER).ok()?;
    let id = env
        .call_static_method(
            "decaf/rt/Bridge",
            "adopt",
            "(Ljava/lang/Object;)J",
            &[JValue::Object(&made)],
        )
        .ok()?
        .j()
        .ok()?;
    ask(|state| {
        state.remember(id, value, false);
        state.backend.host_calls += 1;
        Ok(Some(made.into_raw()))
    })
}

fn loader_value() -> Value {
    Value::Host(HostRef::new(HostKind::FabricLoaderInstance, ""))
}

impl State {
    /// The loader's Java object, once [`ready_loader`] made it. A pin that a dispatch call made
    /// alone does not count: whether it came before the worker's question would be a race.
    fn worker_loader(&self) -> Option<&GlobalRef> {
        if !self.worker_loader_ready {
            return None;
        }
        self.session_pins.get(&self.handles.id(&loader_value())?)
    }
}

/// `f` with the state, for a thread that has no dispatch context. `None` leaves the caller to the
/// ordinary call, which refuses and records it.
fn ask<R>(f: impl FnOnce(&mut State) -> Result<Option<R>, Fail>) -> Option<R> {
    access_context(|state| {
        state.refuse_if_poisoned()?;
        f(state)
    })
    .ok()
    .flatten()
}

/// `WorkerAnswers.readyLoader()`, on dispatch. It counts nothing: no mod asked yet.
pub(super) extern "system" fn ready_loader(mut env: JNIEnv, _class: JClass) {
    worker_boundary(&mut env, (), |env| {
        let made = retrying(env, |state, env| {
            if state.backend.host_only || !state.backend.host().exact_fabric_loader() {
                return Ok(());
            }
            let object = state.encode_value(env, loader_value(), LOADER_DESC)?;
            env.delete_local_ref(object)?;
            state.worker_loader_ready = true;
            Ok(())
        });
        // The first real `getInstance()` meets the same failure and reports it.
        if made.is_err() || ready_mods(env).is_err() {
            let _ = env.exception_clear();
        }
    });
}

/// Make every mod's container, metadata and version on dispatch and hand them to
/// `WorkerAnswers.mods`, by row. An object that cannot be made leaves its place null.
fn ready_mods(env: &mut JNIEnv) -> Result<(), Fail> {
    let columns = retrying(env, |state, env| {
        // Only then does each cross as its own class and stay one object for the session.
        if !state.worker_loader_ready || !state.loader_exact {
            return Ok(None);
        }
        let rows = state.backend.host().exact_mod_rows();
        let mut columns = Vec::new();
        for class in ["java/lang/Object"; 3]
            .into_iter()
            .chain(["java/lang/String"])
        {
            columns.push(env.new_object_array(rows.len() as jint, class, JObject::null())?);
        }
        for (at, row) in rows.iter().enumerate() {
            let (version, text) = row.version.clone().unzip();
            let values = [
                (
                    Some(row.container.clone()),
                    "Lnet/fabricmc/loader/api/ModContainer;",
                ),
                (
                    row.metadata.clone(),
                    "Lnet/fabricmc/loader/api/metadata/ModMetadata;",
                ),
                (version, "Lnet/fabricmc/loader/api/Version;"),
                (
                    text.map(|text| Value::Ref(Some(text))),
                    "Ljava/lang/String;",
                ),
            ];
            for ((value, ty), column) in values.into_iter().zip(&columns) {
                let Some(value) = value else { continue };
                match state.encode_value(env, value, ty) {
                    Ok(object) => {
                        env.set_object_array_element(column, at as jint, &object)?;
                        env.delete_local_ref(object)?;
                    }
                    Err(Fail::Initialize(class)) => return Err(Fail::Initialize(class)),
                    Err(_) => env.exception_clear()?,
                }
            }
        }
        state.worker_mods = rows;
        Ok(Some(columns))
    })?;
    // The state is free again: this runs Java.
    if let Some(columns) = columns {
        let columns: Vec<JValue> = columns
            .iter()
            .map(|column| JValue::Object(column))
            .collect();
        env.call_static_method(
            "decaf/rt/WorkerAnswers",
            "mods",
            "([Ljava/lang/Object;[Ljava/lang/Object;[Ljava/lang/Object;[Ljava/lang/String;)V",
            &columns,
        )?;
    }
    Ok(())
}

/// One of [`LOADER_MEMBERS`], or null. The Java half asks the state whether `recv` is the loader.
fn of_loader(env: &mut JNIEnv, container: bool, recv: &JObject, args: &JObjectArray) -> jobject {
    worker_boundary(env, std::ptr::null_mut(), |env| {
        env.call_static_method(
            "decaf/rt/WorkerAnswers",
            "ofLoader",
            "(ZLjava/lang/Object;[Ljava/lang/Object;)Ljava/lang/Object;",
            &[
                JValue::Bool(container.into()),
                JValue::Object(recv),
                JValue::Object(args),
            ],
        )
        .and_then(|found| found.l())
        .map_or(std::ptr::null_mut(), |found| found.into_raw())
    })
}

/// One of [`MEMBERS`] on an object [`ready_mods`] made, or null. The lookup is Java's, before the
/// state is asked whether the session still answers.
fn member(env: &mut JNIEnv, operation: jint, recv: &JObject) -> jobject {
    worker_boundary(env, std::ptr::null_mut(), |env| {
        let found = env
            .call_static_method(
                "decaf/rt/WorkerAnswers",
                "member",
                "(ILjava/lang/Object;)Ljava/lang/Object;",
                &[JValue::Int(operation), JValue::Object(recv)],
            )
            .and_then(|found| found.l());
        let Ok(found) = found else {
            return std::ptr::null_mut();
        };
        if found.is_null() {
            return std::ptr::null_mut();
        }
        let session = ask(|state| {
            if !state.worker_loader_ready {
                return Ok(None);
            }
            state.backend.host_calls += 1;
            Ok(Some(()))
        });
        session.map_or(std::ptr::null_mut(), |()| found.into_raw())
    })
}

/// `WorkerAnswers.modContainer(loader, id)`: the row of the container, -1 when no such mod is
/// loaded, -2 to refuse the call.
pub(super) extern "system" fn mod_container<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
    receiver: JObject<'l>,
    id: JString<'l>,
) -> jint {
    worker_boundary(&mut env, -2, |env| {
        let id: Option<String> = if id.is_null() {
            None
        } else {
            match env.get_string(&id) {
                Ok(text) => Some(text.into()),
                Err(_) => return -2,
            }
        };
        ask(|state| {
            let Some(pin) = state.worker_loader() else {
                return Ok(None);
            };
            if !env.is_same_object(pin.as_obj(), &receiver)? {
                return Ok(None);
            }
            let host = state.backend.host();
            let row = match host.exact_mod_loaded(id.as_deref()) {
                Some(false) => Some(-1),
                Some(true) => id
                    .and_then(|id| host.exact_container_row(&state.worker_mods, &id))
                    .map(|row| row as jint),
                None => None,
            };
            if row.is_some() {
                state.backend.host_calls += 1;
            }
            Ok(row)
        })
        .unwrap_or(-2)
    })
}

/// `FabricLoader.getInstance()` for a caller [`answer`] let in, or null.
fn loader(env: &mut JNIEnv) -> jobject {
    worker_boundary(env, std::ptr::null_mut(), |env| {
        ask(|state| {
            let Some(pin) = state.worker_loader() else {
                return Ok(None);
            };
            let answer = env.new_local_ref(pin.as_obj())?.into_raw();
            state.backend.host_calls += 1;
            Ok(Some(answer))
        })
        .unwrap_or(std::ptr::null_mut())
    })
}

/// `WorkerAnswers.modLoaded(loader, id)`.
pub(super) extern "system" fn mod_loaded<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
    receiver: JObject<'l>,
    id: JString<'l>,
) -> jint {
    worker_boundary(&mut env, -1, |env| {
        let id: Option<String> = if id.is_null() {
            None
        } else {
            match env.get_string(&id) {
                Ok(text) => Some(text.into()),
                Err(_) => return -1,
            }
        };
        ask(|state| {
            let Some(pin) = state.worker_loader() else {
                return Ok(None);
            };
            if !env.is_same_object(pin.as_obj(), &receiver)? {
                return Ok(None);
            }
            let loaded = state.backend.host().exact_mod_loaded(id.as_deref());
            if loaded.is_some() {
                state.backend.host_calls += 1;
            }
            Ok(loaded.map(jint::from))
        })
        .unwrap_or(-1)
    })
}

/// `WorkerAnswers.pinnedVersion()`: the Java caller proved the shims and the class path. A thread a
/// config plugin started can ask while Mixin still selects, so only later threads are answered.
pub(super) extern "system" fn pinned_version(mut env: JNIEnv, _class: JClass) -> jboolean {
    worker_boundary(&mut env, 0, |_| {
        if !off_dispatch_origin().is_some_and(|(_, _, stage, _)| after_selection(&stage)) {
            return 0;
        }
        let pinned = ask(|state| {
            if !state.pinned_fabric_surface()
                || !state
                    .backend
                    .admits_members(horizon_native_java::hotspot_api::VERSION_QUERY_BASE_MEMBERS)
                || !state.backend.host().exact_version_query(None)
            {
                return Ok(None);
            }
            state.backend.host_calls += 2;
            Ok(Some(()))
        });
        jboolean::from(pinned.is_some())
    })
}

/// Whether a thread of this stage (`ModThreads.Origin`) was started by an entrypoint. A plugin's
/// and an unattributed one's may be older than Mixin's selection.
fn after_selection(stage: &str) -> bool {
    !stage.starts_with("mixin-plugin:") && stage != "construction"
}

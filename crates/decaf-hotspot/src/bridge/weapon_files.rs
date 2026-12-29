//! Better Combat's one read of the server's data packs, during a `SERVER_STARTING` listener:
//! `MultiPackResourceManager.listResources("weapon_attributes", selector)`, and `Resource.open()` on
//! what it listed. `decaf.rt.WeaponFiles` makes the Java objects and says which caller is answered.
//!
//! The ids and bytes are the firing's own (`StdHost::starting_weapon_files`), read from the running
//! game. This module says when they may be used:
//!
//! * **One listener.** [`during`] gives each listener call of such a firing a number that no other
//!   call in the process has. `WeaponFiles` answers `open()` for that number only, and drops its
//!   objects when the call ends, whichever way it ends. The session keeps the number and the
//!   manager's handle, never the files.
//! * **One server.** The receiver must be the running server's own manager, before and after the
//!   selector runs, and at each `open()`.
//! * **The dispatch thread.** The `call` native asks here only on that thread, outside a task
//!   window, in a session that is active and not poisoned.
//! * **The game's own code.** The pinned Fabric surface, and no selected Mixin that may change one
//!   of [`MEMBERS`].
//!
//! No state is borrowed while Java runs: the selector and the sorted map call `Identifier`'s
//! routes. Whatever is not proven takes the ordinary route, which counts it. What stops being true
//! during a call is refused, and nothing listed opens afterwards.
use super::*;
use horizon_native_java::events::WeaponFiles;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};

const RUNTIME_LIST: &str = "(J[Ljava/lang/Object;[[BLjava/lang/Object;)Ljava/lang/Object;";
const RUNTIME_OPEN: &str = "(JLjava/lang/Object;)Ljava/io/InputStream;";
const RUNTIME: &str = "decaf/rt/WeaponFiles";
const MANAGER: &str = "net/minecraft/server/packs/resources/MultiPackResourceManager";
const MANAGER_DESC: &str = "Lnet/minecraft/server/packs/resources/MultiPackResourceManager;";
/// The running server's resource manager (`MinecraftServer.getResourceManager()`).
const MANAGER_KEY: &str = "game/server-owned/resource-manager";
/// Its Java objects stand for no host value.
pub(super) const RESOURCE: &str = "net/minecraft/server/packs/resources/Resource";
const IDENTIFIER_DESC: &str = "Lnet/minecraft/resources/Identifier;";
const LIST_DESC: &str = "(Ljava/lang/String;Lnet/minecraft/server/packs/resources/ResourceManager$Selector;)Ljava/util/Map;";
const OPEN_DESC: &str = "()Ljava/io/InputStream;";
const FOLDER: &str = "weapon_attributes";

/// The game's code that an answer stands for. The manager asks a `FallbackResourceManager` for each
/// namespace, which implements the same interface method.
const MEMBERS: [(&str, &str, &str); 3] = [
    (MANAGER, "listResources", LIST_DESC),
    (
        "net/minecraft/server/packs/resources/FallbackResourceManager",
        "listResources",
        LIST_DESC,
    ),
    (RESOURCE, "open", OPEN_DESC),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FastWeapon {
    List,
    Open,
}

pub(super) fn fast_rows(routes: &Routes) -> Vec<(i32, FastWeapon)> {
    [
        (MANAGER, "listResources", LIST_DESC, FastWeapon::List),
        (RESOURCE, "open", OPEN_DESC, FastWeapon::Open),
    ]
    .into_iter()
    .filter_map(|(owner, name, descriptor, op)| {
        routes
            .declared(owner, name, descriptor)
            .filter(|&id| routes.get(id).is_some_and(|r| r.kind == RouteKind::Virtual))
            .map(|id| (id, op))
    })
    .collect()
}

/// The listener call that runs now, when its firing carries weapon files.
#[derive(Debug)]
pub(super) struct Window {
    firing: u64,
    /// The manager that was asked, from the first list on.
    manager: Option<Value>,
}

/// Numbers the windows of the process, from 1: `WeaponFiles`' state is static, and outlives a
/// session.
static NEXT_FIRING: AtomicU64 = AtomicU64::new(1);

/// Run `body`, one listener's Java call. If its firing carries weapon files, they can be listed and
/// opened until it returns, throws or unwinds.
pub(crate) fn during<'l, R>(env: &mut JNIEnv<'l>, body: impl FnOnce(&mut JNIEnv<'l>) -> R) -> R {
    let Some(outer) = try_with(State::open_weapon_window).ok().flatten() else {
        return body(env);
    };
    // Resolve the runtime before allowing a listing. An older runtime must take the
    // counted route, never throw a linkage error as though it came from the selector.
    if !runtime_ready(env, RUNTIME) {
        let _ = try_with(|state| state.weapon_window = None);
        let ran = catch_unwind(AssertUnwindSafe(|| body(&mut *env)));
        let _ = try_with(|state| state.weapon_window = outer);
        return ran.unwrap_or_else(|payload| resume_unwind(payload));
    }
    let ran = catch_unwind(AssertUnwindSafe(|| body(&mut *env)));
    // A session that no longer answers does not say whether anything was listed.
    if try_with(|state| state.close_weapon_window(outer)).unwrap_or(true) {
        release(env);
    }
    match ran {
        Ok(value) => value,
        Err(payload) => resume_unwind(payload),
    }
}

fn runtime_ready(env: &mut JNIEnv, runtime: &str) -> bool {
    if env.exception_check().unwrap_or(true) {
        return false;
    }
    for (name, descriptor) in [
        ("list", RUNTIME_LIST),
        ("open", RUNTIME_OPEN),
        ("end", "()V"),
    ] {
        if env.get_static_method_id(runtime, name, descriptor).is_err() {
            let _ = env.exception_clear();
            return false;
        }
    }
    true
}

/// Drop what `WeaponFiles` holds. No state is borrowed. An exception that was pending still is.
fn release(env: &mut JNIEnv<'_>) {
    let pending = if env.exception_check().unwrap_or(false) {
        let thrown = env.exception_occurred();
        let _ = env.exception_clear();
        thrown.ok()
    } else {
        None
    };
    if env.call_static_method(RUNTIME, "end", "()V", &[]).is_err() {
        let _ = env.exception_clear();
        let _ = try_with(|state| {
            state
                .backend
                .host()
                .note_unknown_game_hook("hotspot: weapon files not released");
        });
    }
    if let Some(thrown) = pending {
        let _ = env.throw(thrown);
    }
}

/// `Some` when the call was answered here, or left an exception pending. `None` when its route takes
/// it, with nothing counted.
pub(super) fn fast<'l>(
    env: &mut JNIEnv<'l>,
    id: i32,
    op: FastWeapon,
    recv: &JObject<'l>,
    args: &JObjectArray<'l>,
) -> Option<jobject> {
    decaf_hotspot::native::boundary(env, Some(std::ptr::null_mut()), |env| {
        let run = match op {
            FastWeapon::List => list(env, recv, args),
            FastWeapon::Open => open(env, recv),
        };
        match run {
            Ok(answer) => answer.map(JObject::into_raw),
            // The selector's own exception, or a refusal that was counted where it was raised.
            Err(_) if env.exception_check().unwrap_or(false) => Some(std::ptr::null_mut()),
            Err(fail) => {
                native_failure(env, fail, |s| s.member_text(id));
                Some(std::ptr::null_mut())
            }
        }
    })
}

/// A list call that may be answered, and what must still hold when Java returns. It lives as long as
/// the native call.
struct Request {
    session: u64,
    firing: u64,
    files: WeaponFiles,
    marks: (usize, usize),
}

fn list<'l>(
    env: &mut JNIEnv<'l>,
    recv: &JObject<'l>,
    args: &JObjectArray<'l>,
) -> Result<Option<JObject<'l>>, Fail> {
    if recv.is_null() || args.is_null() || env.get_array_length(args)? != 2 {
        return Ok(None);
    }
    let folder = env.get_object_array_element(args, 0)?;
    let selector = env.get_object_array_element(args, 1)?;
    if folder.is_null() || selector.is_null() {
        return Ok(None);
    }
    let Some(request) = retrying(env, |state, env| state.weapon_request(env, recv, &folder))?
    else {
        return Ok(None);
    };
    let map = ask(env, &request, &selector)?;
    let answered = !map.is_null();
    match retrying(env, |state, _| {
        Ok(state.weapon_request_holds(&request, answered))
    }) {
        Ok(true) => Ok(answered.then_some(map)),
        held => {
            release(env);
            Err(held.err().unwrap_or_else(|| {
                Fail::Refuse("weapon files: a call was counted or the server changed".into())
            }))
        }
    }
}

/// `WeaponFiles.list` on this request's rows. Each row's references are deleted as it is stored.
fn ask<'l>(
    env: &mut JNIEnv<'l>,
    request: &Request,
    selector: &JObject<'l>,
) -> Result<JObject<'l>, Fail> {
    let count = i32::try_from(request.files.len())
        .map_err(|_| Fail::Refuse("weapon files: too many".into()))?;
    let ids = env.new_object_array(count, "java/lang/Object", JObject::null())?;
    let files = env.new_object_array(count, "[B", JObject::null())?;
    for (row, (id, bytes)) in (0..count).zip(request.files.iter()) {
        let id = retrying(env, |state, env| {
            let id = Value::Host(HostRef::new(HostKind::Identifier, id.as_str()));
            state.encode_value(env, id, IDENTIFIER_DESC)
        })?;
        env.set_object_array_element(&ids, row, &id)?;
        env.delete_local_ref(id)?;
        let bytes = env.byte_array_from_slice(bytes)?;
        env.set_object_array_element(&files, row, &bytes)?;
        env.delete_local_ref(bytes)?;
    }
    Ok(env
        .call_static_method(
            RUNTIME,
            "list",
            RUNTIME_LIST,
            &[
                JValue::Long(request.firing as jlong),
                JValue::Object(&ids),
                JValue::Object(&files),
                JValue::Object(selector),
            ],
        )?
        .l()?)
}

fn open<'l>(env: &mut JNIEnv<'l>, recv: &JObject<'l>) -> Result<Option<JObject<'l>>, Fail> {
    if recv.is_null() {
        return Ok(None);
    }
    let Some(firing) = retrying(env, |state, _| Ok(state.weapon_listing()))? else {
        return Ok(None);
    };
    // It reads two Java arrays and calls no route.
    let stream = env
        .call_static_method(
            RUNTIME,
            "open",
            RUNTIME_OPEN,
            &[JValue::Long(firing as jlong), JValue::Object(recv)],
        )?
        .l()?;
    if stream.is_null() {
        return Ok(None);
    }
    retrying(env, |state, _| {
        state.backend.host_calls += 1;
        Ok(())
    })?;
    Ok(Some(stream))
}

/// Whether every Mixin on the owner of each of [`MEMBERS`] is known, and leaves the member alone.
fn unwoven(host: &StdHost) -> bool {
    MEMBERS.iter().all(|(owner, name, descriptor)| {
        host.entity_mixins(owner).is_some() && host.game_method_exact(owner, name, descriptor)
    })
}

/// Whether `id` names a file in [`FOLDER`].
fn in_folder(id: &str) -> bool {
    id.split_once(':')
        .and_then(|(_, path)| path.strip_prefix(FOLDER))
        .is_some_and(|rest| rest.starts_with('/'))
}

impl State {
    /// Open a window if the running firing carries weapon files: the window it replaces, for
    /// [`Self::close_weapon_window`].
    fn open_weapon_window(&mut self) -> Option<Option<Window>> {
        self.backend.host().starting_weapon_files()?;
        let valid = self
            .ledger
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .weapon_context
            .get_or_insert_with(|| Arc::new(AtomicBool::new(true)))
            .clone();
        self.backend.host().watch_weapon_context(valid);
        let firing = NEXT_FIRING.fetch_add(1, Ordering::Relaxed);
        Some(self.weapon_window.replace(Window {
            firing,
            manager: None,
        }))
    }

    /// Whether `WeaponFiles` was asked for a list in the window this closes.
    fn close_weapon_window(&mut self, outer: Option<Window>) -> bool {
        std::mem::replace(&mut self.weapon_window, outer)
            .is_none_or(|window| window.manager.is_some())
    }

    fn weapon_surface(&mut self) -> bool {
        self.pinned_fabric_surface() && unwoven(self.backend.host())
    }

    /// Whether `value` is the resource manager of the server that runs now.
    fn is_current_manager(&mut self, value: &Value) -> bool {
        let named = matches!(value, Value::Host(h)
            if h.kind() == HostKind::GameSingleton && h.key() == MANAGER_KEY);
        if !named || self.server_stopped {
            return false;
        }
        // A handle made for no server is stale once one has started. Before that, none is current.
        let unscoped = Value::Host(HostRef::new(HostKind::GameSingleton, MANAGER_KEY));
        let host = self.backend.host();
        host.stale_server(&unscoped) && !host.stale_server(value) && !host.server_views_stopped()
    }

    /// Counts raised by this selector run on dispatch. A concurrent worker's
    /// unrelated counts are still reported. Context refusals, even on a worker,
    /// invalidate the observation independently of these totals.
    pub(super) fn weapon_marks(&mut self) -> (usize, usize) {
        (
            self.unknown_count() - self.backend.host().thread_total(),
            self.raised.len() - self.thread_raised,
        )
    }

    fn weapon_request(
        &mut self,
        env: &mut JNIEnv,
        recv: &JObject,
        folder: &JObject,
    ) -> Result<Option<Request>, Fail> {
        let Some(firing) = self.weapon_window.as_ref().map(|window| window.firing) else {
            return Ok(None);
        };
        let Some(files) = self.backend.host().starting_weapon_files() else {
            return Ok(None);
        };
        if string_value(env, <&JString>::from(folder))? != FOLDER || !self.weapon_surface() {
            return Ok(None);
        }
        self.ensure_models_bound()?;
        let manager = self.decode_value(env, recv, MANAGER_DESC)?;
        if !self.is_current_manager(&manager) {
            return Ok(None);
        }
        if files.is_empty() || !files.iter().all(|(id, _)| in_folder(id)) {
            return Err(Fail::Refuse("weapon files: malformed snapshot".into()));
        }
        if let Some(window) = &mut self.weapon_window {
            window.manager = Some(manager);
        }
        Ok(Some(Request {
            session: self.session_id,
            firing,
            files,
            marks: self.weapon_marks(),
        }))
    }

    /// Whether everything [`Self::weapon_request`] found still holds after Java ran.
    fn weapon_request_holds(&mut self, request: &Request, answered: bool) -> bool {
        let holds = self.session_id == request.session
            && self.weapon_listing() == Some(request.firing)
            && self
                .backend
                .host()
                .starting_weapon_files()
                .is_some_and(|files| Arc::ptr_eq(&files, &request.files))
            && self.weapon_marks() == request.marks;
        if holds && answered {
            self.backend.host_calls += 1;
        }
        holds
    }

    /// The firing whose listed files may be opened now.
    fn weapon_listing(&mut self) -> Option<u64> {
        let window = self.weapon_window.as_ref()?;
        let (firing, manager) = (window.firing, window.manager.clone()?);
        (self.backend.host().starting_weapon_files().is_some()
            && self.is_current_manager(&manager)
            && self.weapon_surface())
        .then_some(firing)
    }
}

#[cfg(test)]
#[path = "weapon_file_tests.rs"]
mod tests;

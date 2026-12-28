//! What mod code is answered off the dispatch thread (`WorkerAnswers.java`, and
//! `docs/hotspot/threads.md`, "Answers off the dispatch thread").
//!
//! Each answer is fixed before the asking thread exists, so no order of the threads changes one:
//! the launch's `FabricLoader` object, whether a mod is loaded, and the pinned game's version
//! name. Dispatch makes the loader's Java object before any mod code runs. A native here reads the
//! state and makes JNI references only: under the state lock it runs no Java, loads no class and
//! waits for no monitor (`threads.md` §7.3). When there is no answer the call goes on to the
//! refusal it always had.
use super::*;

const LOADER: &str = "net/fabricmc/loader/api/FabricLoader";
const LOADER_DESC: &str = "Lnet/fabricmc/loader/api/FabricLoader;";

/// The installed session's route for `FabricLoader.getInstance()`.
static LOADER_ROUTE: AtomicI32 = AtomicI32::new(NO_ROUTE);

pub(super) fn install(state: &State) {
    let route = state
        .routes
        .declared(LOADER, "getInstance", &format!("(){LOADER_DESC}"));
    LOADER_ROUTE.store(route.unwrap_or(NO_ROUTE), Ordering::Release);
}

/// Whether call `id` is `FabricLoader.getInstance()` from a mod thread or a task window.
pub(super) fn asks_loader(id: jint) -> bool {
    id == LOADER_ROUTE.load(Ordering::Acquire)
        && id != NO_ROUTE
        && (in_task_window() || THREAD_CONTEXT.get() == ThreadContext::Outside)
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
        if made.is_err() {
            let _ = env.exception_clear();
        }
    });
}

/// `FabricLoader.getInstance()` for a caller [`asks_loader`] named, or null.
pub(super) fn loader(env: &mut JNIEnv) -> jobject {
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
            if !state.pinned_fabric_surface() || !state.backend.host().exact_version_query(None) {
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

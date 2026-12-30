//! `ResourceManagerHelper.registerReloadListener(IdentifiableResourceReloadListener)`.
//!
//! Fabric reads the listener's own id and dependencies while it registers it. The listener is a
//! mod's Java object. The host's model used to run the mod's `getFabricId` body itself, from the
//! class files the launch linked, against a handle whose fields it has never seen. A
//! `return this.id` then read `null`, and the mod got Fabric's "The listener identifier should
//! not be null." for an id it had set (MoogsStructureLib's `FabricReloadListener`).
//!
//! So the `call` native replays the bytecode of `ResourceManagerHelperImpl` (fabric-api
//! 0.168.0+26.3, resource loader v0 3.3.29) with the state released around each Java call:
//!
//! ```text
//! resourceLoader.registerReloadListener(listener.getFabricId(), listener);
//! listener.getFabricDependencies().forEach(id ->
//!     resourceLoader.addListenerOrdering(id, listener.getFabricId()));
//! ```
//!
//! Both `ResourceLoader` calls take that interface's own routes, so the null, duplicate and
//! self-dependency checks are the ones an explicit v1 registration meets. `addReloadListener` is
//! a default method that only calls `registerReloadListener`. `getFabricDependencies` is a default
//! method that answers `Collections.emptyList()`; the shim makes it a stub, so it is answered here.
//!
//! The listener is recorded, not run: Decaf has no resource reload. Each registration answered
//! here counts one [`NOT_RUN`], so a report never reads as if the listener's data had loaded.

use super::{
    Fail, JNIEnv, JObject, JObjectArray, RouteKind, Routes, State, Value, native_failure,
    placeholder_call, retrying,
};
use horizon_native_java::hotspot_api;
use jni::sys::jobject;

const HELPER: &str = "net/fabricmc/fabric/api/resource/ResourceManagerHelper";
const HELPER_DESC: &str = "Lnet/fabricmc/fabric/api/resource/ResourceManagerHelper;";
const LISTENER: &str = "net/fabricmc/fabric/api/resource/IdentifiableResourceReloadListener";
const REGISTER_IDENTIFIED: &str =
    "(Lnet/fabricmc/fabric/api/resource/IdentifiableResourceReloadListener;)V";
const LOADER: &str = "net/fabricmc/fabric/api/resource/v1/ResourceLoader";
const REGISTER: &str = "(Lnet/minecraft/resources/Identifier;Lnet/minecraft/server/packs/resources/PreparableReloadListener;)V";
const ORDER: &str = "(Lnet/minecraft/resources/Identifier;Lnet/minecraft/resources/Identifier;)V";
const IDENTIFIER: &str = "net/minecraft/resources/Identifier";
const IDENTIFIER_DESC: &str = "Lnet/minecraft/resources/Identifier;";
const PREPARABLE_DESC: &str = "Lnet/minecraft/server/packs/resources/PreparableReloadListener;";

/// A listener Fabric would run at every reload of its pack type.
pub(super) const NOT_RUN: &str = "fabric resource reload listener (not run)";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FastReload {
    Register,
    /// `IdentifiableResourceReloadListener.getFabricDependencies()`, the interface's own body.
    NoDependencies,
}

pub(super) fn fast_rows(routes: &Routes) -> Vec<(i32, FastReload)> {
    [
        (
            HELPER,
            "registerReloadListener",
            REGISTER_IDENTIFIED,
            FastReload::Register,
        ),
        (
            HELPER,
            "addReloadListener",
            REGISTER_IDENTIFIED,
            FastReload::Register,
        ),
        (
            LISTENER,
            "getFabricDependencies",
            "()Ljava/util/Collection;",
            FastReload::NoDependencies,
        ),
    ]
    .into_iter()
    .filter_map(|(owner, name, descriptor, op)| {
        routes
            .declared(owner, name, descriptor)
            .filter(|&id| routes.kind(id) == Some(RouteKind::Virtual))
            .map(|id| (id, op))
    })
    .collect()
}

/// `Some` when the call was answered here (null for `void`, or with an exception pending), `None`
/// when nothing ran and its route takes it.
pub(super) fn fast<'l>(
    env: &mut JNIEnv<'l>,
    id: i32,
    op: FastReload,
    recv: &JObject<'l>,
    args: &JObjectArray<'l>,
) -> Option<jobject> {
    decaf_hotspot::native::boundary(env, Some(std::ptr::null_mut()), |env| {
        let run = match op {
            FastReload::Register => register(env, recv, args),
            FastReload::NoDependencies => no_dependencies(env, recv),
        };
        match run {
            Ok(answer) => answer,
            // The mod's own exception, or a nested call's refusal.
            Err(_) if env.exception_check().unwrap_or(false) => Some(std::ptr::null_mut()),
            Err(fail) => {
                native_failure(env, fail, |s| s.member_text(id));
                Some(std::ptr::null_mut())
            }
        }
    })
}

fn no_dependencies<'l>(env: &mut JNIEnv<'l>, recv: &JObject<'l>) -> Result<Option<jobject>, Fail> {
    if recv.is_null() {
        return Ok(None);
    }
    let empty = env
        .call_static_method(
            "java/util/Collections",
            "emptyList",
            "()Ljava/util/List;",
            &[],
        )?
        .l()?;
    Ok(Some(empty.into_raw()))
}

fn fabric_id<'l>(env: &mut JNIEnv<'l>, listener: &JObject<'l>) -> Result<JObject<'l>, Fail> {
    Ok(env
        .call_method(
            listener,
            "getFabricId",
            "()Lnet/minecraft/resources/Identifier;",
            &[],
        )?
        .l()?)
}

fn register<'l>(
    env: &mut JNIEnv<'l>,
    recv: &JObject<'l>,
    args: &JObjectArray<'l>,
) -> Result<Option<jobject>, Fail> {
    if recv.is_null() || args.is_null() || env.get_array_length(args)? != 1 {
        return Ok(None);
    }
    let listener = env.get_object_array_element(args, 0)?;
    if listener.is_null() {
        // The route answers Java's NullPointerException.
        return Ok(None);
    }
    let Some((session, loader)) = retrying(env, |state, env| state.reload_loader(env, recv))?
    else {
        return Ok(None);
    };
    let id = fabric_id(env, &listener)?;
    retrying(env, |state, env| {
        state.loader_call(
            env,
            session,
            &loader,
            ("registerReloadListener", REGISTER),
            [(&id, IDENTIFIER_DESC), (&listener, PREPARABLE_DESC)],
        )?;
        state.backend.host().note_unknown_game_hook(NOT_RUN);
        Ok(())
    })?;
    env.delete_local_ref(id)?;

    let dependencies = env
        .call_method(
            &listener,
            "getFabricDependencies",
            "()Ljava/util/Collection;",
            &[],
        )?
        .l()?;
    if dependencies.is_null() {
        env.throw_new(
            "java/lang/NullPointerException",
            "Cannot invoke \"java.util.Collection.forEach(java.util.function.Consumer)\" because the return value of \"net.fabricmc.fabric.api.resource.IdentifiableResourceReloadListener.getFabricDependencies()\" is null",
        )?;
        return Ok(Some(std::ptr::null_mut()));
    }
    // `Iterable.forEach`'s own loop.
    let iterator = env
        .call_method(&dependencies, "iterator", "()Ljava/util/Iterator;", &[])?
        .l()?;
    while env.call_method(&iterator, "hasNext", "()Z", &[])?.z()? {
        let dependency = env
            .call_method(&iterator, "next", "()Ljava/lang/Object;", &[])?
            .l()?;
        if !env.is_instance_of(&dependency, IDENTIFIER)? {
            return Err(Fail::Refuse(
                "a reload listener's dependency is not an Identifier".into(),
            ));
        }
        // Fabric's lambda asks the listener again for each dependency.
        let id = fabric_id(env, &listener)?;
        retrying(env, |state, env| {
            state.loader_call(
                env,
                session,
                &loader,
                ("addListenerOrdering", ORDER),
                [(&dependency, IDENTIFIER_DESC), (&id, IDENTIFIER_DESC)],
            )
        })?;
        env.delete_local_ref(id)?;
        env.delete_local_ref(dependency)?;
    }
    Ok(Some(std::ptr::null_mut()))
}

impl State {
    /// The session, and the `resourceLoader` field of the helper `recv` is.
    fn reload_loader(
        &mut self,
        env: &mut JNIEnv,
        recv: &JObject,
    ) -> Result<Option<(u64, Value)>, Fail> {
        self.ensure_models_bound()?;
        let helper = self.decode_value(env, recv, HELPER_DESC)?;
        Ok(hotspot_api::resource_helper_loader(&helper).map(|loader| (self.session_id, loader)))
    }

    /// One `void` call on `loader`, through its declared route.
    fn loader_call(
        &mut self,
        env: &mut JNIEnv,
        session: u64,
        loader: &Value,
        (name, descriptor): (&str, &str),
        operands: [(&JObject, &str); 2],
    ) -> Result<(), Fail> {
        if session != self.session_id {
            return Err(Fail::Refuse(
                "a reload listener registration crossed sessions".into(),
            ));
        }
        self.ensure_models_bound()?;
        let id = self
            .routes
            .declared(LOADER, name, descriptor)
            .ok_or_else(|| Fail::Refuse(format!("no route for {LOADER}#{name}{descriptor}")))?;
        let Some(route) = self.admit_route(id, Some(loader))? else {
            return Err(Fail::Refuse(format!(
                "{LOADER}#{name}{descriptor} was not admitted"
            )));
        };
        let mut values = Vec::with_capacity(operands.len());
        for (object, ty) in operands {
            let value = self.decode_value(env, object, ty)?;
            if let Some(call) = placeholder_call(&value) {
                return Err(Fail::Placeholder(call));
            }
            values.push(value);
        }
        let answer = self.backend.dispatch(&route, Some(loader), &values, &[])?;
        if matches!(answer, Value::Void) {
            Ok(())
        } else {
            Err(Fail::Refuse(format!(
                "{LOADER}#{name}{descriptor} was not modelled"
            )))
        }
    }
}

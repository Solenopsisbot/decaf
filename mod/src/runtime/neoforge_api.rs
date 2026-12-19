//! Small, exact answers for the NeoForge API's loader state.
//!
//! These calls are safe to answer because the native runtime owns the active
//! mod id while it runs a constructor or lifecycle callback. Calls which need
//! the real game or loader state continue through the counted boundary.
//!
//! `DatagenModLoader.isRunningDataGen()` is exact only for the normal game
//! launch. A data-generator host must seed its launch mode before asking it;
//! an unknown mode is counted rather than answered as `false`.

use crate::runtime::{Host, MethodRef, StdHost, Value, host_service};

const MOD_LOADING_CONTEXT: &str = "net/neoforged/fml/ModLoadingContext";
const FML_LOADER: &str = "net/neoforged/fml/loading/FMLLoader";

pub(crate) fn static_call(host: &mut StdHost, r: &MethodRef) -> Option<Value> {
    match (r.owner.as_str(), r.name.as_str(), r.descriptor.as_str()) {
        (MOD_LOADING_CONTEXT, "get", "()Lnet/neoforged/fml/ModLoadingContext;") => Some(
            host_service::thread_local_loader_singleton(MOD_LOADING_CONTEXT),
        ),
        (FML_LOADER, "isProduction", "()Z") => Some(Value::Int(1)),
        (FML_LOADER, "getGameDir", "()Ljava/nio/file/Path;") if host.sandbox_paths => {
            Some(crate::runtime::host_path::path_value("/horizon/game"))
        }
        _ => None,
    }
}

pub(crate) fn instance_call(host: &mut StdHost, r: &MethodRef, receiver: &Value) -> Option<Value> {
    if host_service::loader_key(receiver) == Some(MOD_LOADING_CONTEXT)
        && host_service::is_current_context(receiver) != Some(true)
    {
        return None;
    }
    let key = host_service::loader_key(receiver)?;
    match (
        key,
        r.owner.as_str(),
        r.name.as_str(),
        r.descriptor.as_str(),
    ) {
        (
            MOD_LOADING_CONTEXT,
            MOD_LOADING_CONTEXT,
            "getActiveContainer",
            "()Lnet/neoforged/fml/ModContainer;",
        ) => {
            let id = host
                .neoforge_imc()
                .and_then(|(imc, _)| crate::runtime::neoforge_imc::active_id(imc))
                .unwrap_or_else(|| "minecraft".to_owned());
            Some(host.neoforge_container(&id))
        }
        // `ModLoadingContext.registerExtensionPoint(point, supplier)` is
        // `getActiveContainer().registerExtensionPoint(point, supplier)` (the `minecraft` container
        // when none is active), whose body is an `IdentityHashMap.put`: `void`, as the container's
        // own call is (`neoforge_loader.rs`).
        (
            MOD_LOADING_CONTEXT,
            MOD_LOADING_CONTEXT,
            "registerExtensionPoint",
            "(Ljava/lang/Class;Ljava/util/function/Supplier;)V",
        ) => Some(Value::Void),
        (
            MOD_LOADING_CONTEXT,
            MOD_LOADING_CONTEXT,
            "getActiveNamespace",
            "()Ljava/lang/String;",
        ) => Some(Value::Ref(Some(
            host.neoforge_imc()
                .and_then(|(imc, _)| crate::runtime::neoforge_imc::active_id(imc))
                .unwrap_or_else(|| "minecraft".to_owned()),
        ))),
        (FML_LOADER, FML_LOADER, "getGameDir", "()Ljava/nio/file/Path;") if host.sandbox_paths => {
            Some(crate::runtime::host_path::path_value("/horizon/game"))
        }
        _ => None,
    }
}

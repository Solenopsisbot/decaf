//! Registration-only models for Fabric resource-loader v0/v1 and NeoForge's
//! client reload listener event.  The listener callbacks themselves never run.

use crate::runtime::host_ref::{HostKind, HostRef, Methods, Nested, instance_of_class};
use crate::runtime::{Host, MethodRef, NativeError, Runtime, StdHost, Value};
use std::collections::BTreeMap;

const HELPER_API: &str = "net/fabricmc/fabric/api/resource/ResourceManagerHelper";
const CONVERTER: &str = "net/minecraft/resources/FileToIdConverter";
const PREFIX: &str = "\u{0}client-reload/";

fn identity_equals(
    handle: &HostRef,
    other: &Value,
    _: &mut dyn Nested,
) -> Result<Option<bool>, NativeError> {
    Ok(match other {
        Value::Host(other) if other.kind() == handle.kind() => handle.same_object(other),
        _ => Some(false),
    })
}
fn converter_equals(
    handle: &HostRef,
    other: &Value,
    _: &mut dyn Nested,
) -> Result<Option<bool>, NativeError> {
    Ok(match other {
        Value::Host(other) if other.kind() == HostKind::FileToIdConverter => {
            Some(handle.values() == other.values())
        }
        _ => Some(false),
    })
}

pub(crate) const HELPER_METHODS: Methods = Methods {
    to_string: |_, _| Ok(None),
    hash_code: |_, _| Ok(None),
    equals: identity_equals,
    instance_of: instance_of_class,
    crosses_jars: |_, _| false,
    compare_to: None,
};
pub(crate) const CONVERTER_METHODS: Methods = Methods {
    to_string: |handle, _| {
        let Some((prefix, extension)) = parts(handle) else {
            return Ok(None);
        };
        Ok(Some(format!(
            "FileToIdConverter[prefix={prefix}, extension={extension}]"
        )))
    },
    hash_code: |handle, _| {
        Ok(parts(handle)
            .map(|(prefix, extension)| {
                Some(
                    crate::runtime::jdk_model::java_string_hash(&prefix)
                        .wrapping_mul(31)
                        .wrapping_add(crate::runtime::jdk_model::java_string_hash(&extension)),
                )
            })
            .unwrap_or(None))
    },
    equals: converter_equals,
    instance_of: instance_of_class,
    crosses_jars: |_, _| true,
    compare_to: None,
};

pub(crate) fn helper_types(_: &str) -> &'static [&'static str] {
    &[HELPER_API]
}
pub(crate) fn converter_class(_: &str) -> &str {
    CONVERTER
}

fn parts(handle: &HostRef) -> Option<(String, String)> {
    let values = handle.values()?;
    match values.as_slice() {
        [Value::Ref(Some(prefix)), Value::Ref(Some(extension))] => {
            Some((prefix.clone(), extension.clone()))
        }
        _ => None,
    }
}
fn pack_name(value: &Value) -> Option<&str> {
    let Value::Ref(Some(text)) = value else {
        return None;
    };
    text.strip_prefix("enum/net/minecraft/server/packs/PackType/")
}
fn helper(pack: &Value) -> Option<Value> {
    Some(Value::Host(HostRef::of_values(
        HostKind::FabricResourceManagerHelper,
        &[Value::Ref(Some(pack_name(pack)?.to_owned()))],
    )))
}

/// `ResourceManagerHelperImpl.resourceLoader`: the constructor's `ResourceLoader.get(type)`.
pub(crate) fn helper_loader(helper: &Value) -> Option<Value> {
    let Value::Host(handle) = helper else {
        return None;
    };
    if handle.kind() != HostKind::FabricResourceManagerHelper {
        return None;
    }
    let pack = handle.values()?;
    let name = crate::runtime::expect_ref(pack.first()?)?;
    crate::runtime::host_fabric_runtime::resource_loader(&Value::Ref(Some(format!(
        "enum/net/minecraft/server/packs/PackType/{name}"
    ))))
}
fn converter(prefix: &str) -> Value {
    converter_of(prefix, ".json")
}
/// The record `new FileToIdConverter(prefix, extension)` builds. 26.3's canonical
/// constructor stores its two arguments and does nothing else.
pub(crate) fn converter_of(prefix: &str, extension: &str) -> Value {
    Value::Host(HostRef::of_values(
        HostKind::FileToIdConverter,
        &[
            Value::Ref(Some(prefix.to_owned())),
            Value::Ref(Some(extension.to_owned())),
        ],
    ))
}
fn id_text(value: &Value) -> Option<&str> {
    crate::runtime::host_ids::identifier_key(value)
}
fn registration_id(value: &Value) -> Option<String> {
    id_text(value)
        .map(str::to_owned)
        .or_else(|| crate::runtime::jar_object::object_key(value).map(|key| format!("object/{key}")))
}
fn state_key(resource: &str, id: &str) -> String {
    format!("{PREFIX}{resource}/{id}")
}
fn duplicate(class: &str, message: String) -> NativeError {
    NativeError::UncaughtException {
        class: class.into(),
        message: Some(message),
        frame: None,
    }
}

fn null_pointer(message: &str) -> NativeError {
    NativeError::UncaughtException {
        class: "java/lang/NullPointerException".into(),
        message: Some(message.into()),
        frame: None,
    }
}

fn listener_identity(value: &Value) -> Option<String> {
    match value {
        Value::Host(handle) => Some(format!("{}:{}", handle.kind() as usize, handle.key())),
        _ => None,
    }
}

fn listener_key(resource: &str, listener: &Value) -> Option<String> {
    Some(format!(
        "{PREFIX}{resource}\0listener\0{}",
        listener_identity(listener)?
    ))
}

fn order_key(resource: &str) -> String {
    format!("{PREFIX}{resource}\0order")
}

fn append_order(fields: &mut BTreeMap<String, Value>, resource: &str, id: &str) {
    let key = order_key(resource);
    let mut order = match fields.get(&key) {
        Some(Value::Ref(Some(order))) => order.clone(),
        _ => String::new(),
    };
    if !order.is_empty() {
        order.push('\0');
    }
    order.push_str(id);
    fields.insert(key, Value::Ref(Some(order)));
}

fn register_in(
    fields: &mut BTreeMap<String, Value>,
    resource: &str,
    id: &str,
    listener: &Value,
    duplicate_class: &str,
    duplicate_id_message: String,
    duplicate_listener_message: String,
) -> Result<(), NativeError> {
    let key = state_key(resource, id);
    if fields.contains_key(&key) {
        return Err(duplicate(duplicate_class, duplicate_id_message));
    }
    if let Some(listener_key) = listener_key(resource, listener)
        && let Some(Value::Ref(Some(old_id))) = fields.get(&listener_key)
    {
        return Err(duplicate(
            duplicate_class,
            duplicate_listener_message.replace("{old}", old_id),
        ));
    }
    fields.insert(key, Value::Ref(Some("registered".into())));
    if let Some(listener_key) = listener_key(resource, listener) {
        fields.insert(listener_key, Value::Ref(Some(id.into())));
    }
    append_order(fields, resource, id);
    Ok(())
}

fn add_order(
    fields: &mut BTreeMap<String, Value>,
    resource: &str,
    first: &str,
    second: &str,
) -> Result<(), NativeError> {
    if first == second {
        return Err(duplicate(
            "java/lang/IllegalArgumentException",
            "Tried to add a phase that depends on itself.".into(),
        ));
    }
    fields.insert(
        format!("{PREFIX}{resource}\0edge\0{first}\0{second}"),
        Value::Ref(Some("ordered".into())),
    );
    Ok(())
}

fn id_argument(value: Option<&Value>, message: &str) -> Result<Option<String>, NativeError> {
    let Some(value) = value else {
        return Ok(None);
    };
    if matches!(value, Value::Ref(None)) {
        return Err(null_pointer(message));
    }
    Ok(registration_id(value))
}

/// A collection handle's elements; nothing for any other value (a
/// collection is a handle, #156 P14d2).
fn collection_items<H: Host>(runtime: &Runtime<'_, H>, value: &Value) -> Option<Vec<Value>> {
    runtime.host.mutable_collection_values(value)
}

/// The listener's `getFabricDependencies()`, or `None` where the class keeps
/// the interface's default (`Collections.emptyList()`: no dependencies).
fn invoke_dependency_method<H: Host>(
    runtime: &mut Runtime<'_, H>,
    class: &str,
    listener: Value,
) -> Result<Option<Value>, NativeError> {
    match runtime.invoke(
        class,
        "getFabricDependencies",
        "()Ljava/util/Collection;",
        Some(listener.clone()),
        &[],
    ) {
        Err(NativeError::MissingMethod(_)) => Ok(None),
        result => result.map(Some),
    }
}

pub(crate) fn static_field(owner: &str, name: &str, descriptor: &str) -> Option<Value> {
    if matches!(
        owner,
        "net/fabricmc/fabric/api/resource/v1/pack/PackActivationType"
            | "net/fabricmc/fabric/api/resource/ResourcePackActivationType"
    ) && matches!(name, "NORMAL" | "DEFAULT_ENABLED" | "ALWAYS_ENABLED")
        && descriptor == format!("L{owner};")
    {
        return Some(Value::Ref(Some(format!("enum/{owner}/{name}"))));
    }
    // `ResourceReloaderKeys$Client.<clinit>` (fabric-resource-loader-v1 3.1.2) stores one
    // `Identifier.withDefaultNamespace("models")` in `MODELS`. The deprecated class (v0 3.3.29)
    // copies that reference into its own `MODELS` in its `<clinit>`, so both fields hold one
    // object, and no other `Identifier` with the same text is that object.
    if matches!(
        owner,
        "net/fabricmc/fabric/api/resource/ResourceReloadListenerKeys"
            | "net/fabricmc/fabric/api/resource/v1/reloader/ResourceReloaderKeys$Client"
    ) && name == "MODELS"
        && descriptor == "Lnet/minecraft/resources/Identifier;"
    {
        return Some(crate::runtime::host_ids::static_identifier("minecraft:models"));
    }
    let text = match owner {
        "net/fabricmc/fabric/api/resource/v1/reloader/ResourceReloaderKeys" => match name {
            "BEFORE_VANILLA" => "fabric:before_vanilla",
            "AFTER_VANILLA" => "fabric:after_vanilla",
            _ => return None,
        },
        "net/fabricmc/fabric/api/resource/v1/reloader/ResourceReloaderKeys$Client" => match name {
            "BLOCK_ENTITY_RENDER_DISPATCHER" => "minecraft:block_entity_render_dispatcher",
            "CLOUD_RENDERER" => "minecraft:cloud_renderer",
            "EQUIPMENT_ASSETS" => "minecraft:equipment_assets",
            "ENTITY_RENDER_DISPATCHER" => "minecraft:entity_render_dispatcher",
            "DRY_FOLIAGE_COLOR" => "minecraft:dry_foliage_color",
            "FOLIAGE_COLOR" => "minecraft:foliage_color",
            "FONTS" => "minecraft:fonts",
            "GAME_RENDERER" => "minecraft:game_renderer",
            "GRASS_COLOR" => "minecraft:grass_color",
            "ATLAS" => "minecraft:atlas",
            "LANGUAGES" => "minecraft:languages",
            "PARTICLES" => "minecraft:particles",
            "SHADERS" => "minecraft:shaders",
            "SOUNDS" => "minecraft:sounds",
            "SPLASH_TEXTS" => "minecraft:splash_texts",
            "TEXTURES" => "minecraft:textures",
            "WAYPOINT_STYLE" => "minecraft:waypoint_style",
            _ => return None,
        },
        _ => return None,
    };
    (descriptor == "Lnet/minecraft/resources/Identifier;")
        .then(|| crate::runtime::host_ids::identifier_of_text(text))
}

pub(crate) fn static_call(
    host: &mut StdHost,
    r: &MethodRef,
    args: &[Value],
) -> Option<Result<Value, NativeError>> {
    match (r.owner.as_str(), r.name.as_str(), r.descriptor.as_str()) {
        (
            "net/fabricmc/fabric/api/resource/ResourceManagerHelper",
            "get",
            "(Lnet/minecraft/server/packs/PackType;)Lnet/fabricmc/fabric/api/resource/ResourceManagerHelper;",
        ) => Some(
            helper(args.first()?)
                .map(Ok)
                .unwrap_or_else(|| Err(NativeError::UnknownHostCall(r.clone()))),
        ),
        (
            "net/fabricmc/fabric/api/resource/v1/DataResourceLoader",
            "get",
            "()Lnet/fabricmc/fabric/api/resource/v1/DataResourceLoader;",
        ) => Some(Ok(Value::Host(HostRef::of_values(
            HostKind::FabricResourceLoader,
            &[Value::Ref(Some("DATA_RESOURCE".into()))],
        )))),
        (
            "net/minecraft/resources/FileToIdConverter",
            "json",
            "(Ljava/lang/String;)Lnet/minecraft/resources/FileToIdConverter;",
        ) => Some(match args {
            [Value::Ref(Some(prefix))] => Ok(converter(prefix)),
            _ => host.unknown_host_call(r),
        }),
        _ => None,
    }
}

fn substring_error(begin: i64, end: i64, length: i64) -> NativeError {
    NativeError::UncaughtException {
        class: "java/lang/StringIndexOutOfBoundsException".into(),
        message: Some(format!(
            "Range [{begin}, {end}) out of bounds for length {length}"
        )),
        frame: None,
    }
}

fn id_transform(handle: &HostRef, id: &Value, to_file: bool) -> Result<Value, NativeError> {
    let Some((prefix, extension)) = parts(handle) else {
        return Err(NativeError::UnknownHostCall(MethodRef {
            owner: CONVERTER.into(),
            name: "fileToId".into(),
            descriptor:
                "(Lnet/minecraft/resources/Identifier;)Lnet/minecraft/resources/Identifier;".into(),
        }));
    };
    let Some(id) = id_text(id) else {
        return Err(null_pointer(
            "Cannot invoke \"net.minecraft.resources.Identifier.getPath()\" because \"id\" is null",
        ));
    };
    let Some((namespace, path)) = id.split_once(':') else {
        return Err(NativeError::UnknownHostCall(MethodRef {
            owner: CONVERTER.into(),
            name: if to_file { "idToFile" } else { "fileToId" }.into(),
            descriptor:
                "(Lnet/minecraft/resources/Identifier;)Lnet/minecraft/resources/Identifier;".into(),
        }));
    };
    if to_file {
        return Ok(crate::runtime::host_ids::identifier(
            namespace,
            &format!("{prefix}/{path}{extension}"),
        ));
    }
    // FileToIdConverter.fileToId deliberately performs two unchecked
    // String.substring calls.  It does not first test prefix/extension.
    let begin = prefix.len() as i64 + 1;
    let end = path.len() as i64 - extension.len() as i64;
    if begin < 0 || end < begin || end > path.len() as i64 {
        return Err(substring_error(begin, end, path.len() as i64));
    }
    Ok(crate::runtime::host_ids::identifier(
        namespace,
        &path[begin as usize..end as usize],
    ))
}

#[allow(clippy::question_mark)]
pub(crate) fn host_instance_call(
    host: &mut StdHost,
    r: &MethodRef,
    receiver: &Value,
    args: &[Value],
) -> Option<Result<Value, NativeError>> {
    if crate::runtime::host_game_event::fired_event(receiver)
        == Some(crate::runtime::events::GameEvent::ClientReloadListeners)
    {
        if r.name == "addListener" {
            let Some(id) =
                (match id_argument(args.first(), "The listener identifier should not be null.") {
                    Ok(id) => id,
                    Err(error) => return Some(Err(error)),
                })
            else {
                return None;
            };
            let Some(listener) = args.get(1) else {
                return None;
            };
            if matches!(listener, Value::Ref(None)) {
                return Some(Err(null_pointer("The listener should not be null.")));
            }
            return Some(
                register_in(
                    std::sync::Arc::make_mut(&mut host.persistent_static_fields),
                    "neoforge-client",
                    &id,
                    listener,
                    "java/lang/IllegalArgumentException",
                    format!("Attempted to register two reload listeners for the same key: {id}"),
                    format!("Attempted to register two reload listeners for the same key: {id}"),
                )
                .map(|_| Value::Void),
            );
        }
        if r.name == "addDependency" {
            let Some(first) = (match id_argument(
                args.first(),
                "The first listener identifier should not be null.",
            ) {
                Ok(id) => id,
                Err(error) => return Some(Err(error)),
            }) else {
                return None;
            };
            let Some(second) = (match id_argument(
                args.get(1),
                "The second listener identifier should not be null.",
            ) {
                Ok(id) => id,
                Err(error) => return Some(Err(error)),
            }) else {
                return None;
            };
            for id in [&first, &second] {
                if !host
                    .persistent_static_fields
                    .contains_key(&state_key("neoforge-client", id))
                {
                    return Some(Err(duplicate(
                        "java/lang/IllegalArgumentException",
                        format!("Unknown reload listener: {id}"),
                    )));
                }
            }
            return Some(
                add_order(
                    std::sync::Arc::make_mut(&mut host.persistent_static_fields),
                    "neoforge-client",
                    &first,
                    &second,
                )
                .map(|_| Value::Void),
            );
        }
    }
    let Value::Host(handle) = receiver else {
        return None;
    };
    if handle.kind() != HostKind::FileToIdConverter {
        let _ = host;
        return None;
    }
    let missing = || NativeError::UnknownHostCall(r.clone());
    if let [id] = args
        && !matches!(id, Value::Ref(None))
    {
        let valid = id_text(id)
            .and_then(|s| s.split_once(':'))
            .is_some_and(|(ns, path)| {
                crate::runtime::java_identifier::checked(crate::runtime::host_ids::IDENTIFIER, ns, path).is_ok()
            });
        if !valid {
            return Some(host.unknown_host_call(r));
        }
    }
    Some(match (r.name.as_str(), r.descriptor.as_str()) {
        (
            "idToFile",
            "(Lnet/minecraft/resources/Identifier;)Lnet/minecraft/resources/Identifier;",
        ) => id_transform(handle, args.first()?, true),
        (
            "fileToId",
            "(Lnet/minecraft/resources/Identifier;)Lnet/minecraft/resources/Identifier;",
        ) => id_transform(handle, args.first()?, false),
        ("extensionMatches", "(Lnet/minecraft/resources/Identifier;)Z") => {
            let Some(id) = id_text(args.first()?) else {
                if matches!(args.first(), Some(Value::Ref(None))) {
                    return Some(Err(null_pointer(
                        "Cannot invoke \"net.minecraft.resources.Identifier.getPath()\" because \"id\" is null",
                    )));
                }
                return Some(Err(missing()));
            };
            let (_, path) = id.split_once(':')?;
            let answer = parts(handle).is_some_and(|(_, ext)| path.ends_with(&ext));
            Ok(Value::Int(i32::from(answer)))
        }
        ("prefixMatches", "(Lnet/minecraft/resources/Identifier;)Z") => {
            let Some(id) = id_text(args.first()?) else {
                if matches!(args.first(), Some(Value::Ref(None))) {
                    return Some(Err(null_pointer(
                        "Cannot invoke \"net.minecraft.resources.Identifier.getPath()\" because \"id\" is null",
                    )));
                }
                return Some(Err(missing()));
            };
            let (_, path) = id.split_once(':')?;
            let answer = parts(handle).is_some_and(|(prefix, _)| path.starts_with(&prefix));
            Ok(Value::Int(i32::from(answer)))
        }
        ("matches", "(Lnet/minecraft/resources/Identifier;)Z") => {
            let Some(id) = id_text(args.first()?) else {
                if matches!(args.first(), Some(Value::Ref(None))) {
                    return Some(Err(null_pointer(
                        "Cannot invoke \"net.minecraft.resources.Identifier.getPath()\" because \"id\" is null",
                    )));
                }
                return Some(Err(missing()));
            };
            let (_, path) = id.split_once(':')?;
            let answer = parts(handle)
                .is_some_and(|(prefix, ext)| path.starts_with(&prefix) && path.ends_with(&ext));
            Ok(Value::Int(i32::from(answer)))
        }
        ("prefix", "()Ljava/lang/String;") => parts(handle)
            .map(|(prefix, _)| Value::Ref(Some(prefix.to_owned())))
            .ok_or_else(missing),
        ("extension", "()Ljava/lang/String;") => parts(handle)
            .map(|(_, extension)| Value::Ref(Some(extension.to_owned())))
            .ok_or_else(missing),
        _ => return None,
    })
}

fn register(
    runtime: &mut Runtime<'_, impl Host>,
    resource: &str,
    id: &str,
    listener: &Value,
    duplicate_class: &str,
    duplicate_id_message: String,
    duplicate_listener_message: String,
) -> Result<Value, NativeError> {
    register_in(
        std::sync::Arc::make_mut(&mut runtime.static_fields),
        resource,
        id,
        listener,
        duplicate_class,
        duplicate_id_message,
        duplicate_listener_message,
    )?;
    Ok(Value::Void)
}

#[allow(clippy::question_mark)]
pub(crate) fn runtime_instance_call<H: Host>(
    runtime: &mut Runtime<'_, H>,
    r: &MethodRef,
    receiver: &Value,
    args: &[Value],
) -> Option<Result<Value, NativeError>> {
    let kind = match receiver {
        Value::Host(handle) => handle.kind(),
        _ => return None,
    };
    if matches!(
        kind,
        HostKind::FabricResourceManagerHelper | HostKind::FabricResourceLoader
    ) {
        let resource = match receiver {
            Value::Host(handle) => handle.values()?.first()?.clone(),
            _ => return None,
        };
        let resource = crate::runtime::expect_ref(&resource)?.to_owned();
        if matches!(
            r.name.as_str(),
            "registerReloadListener" | "registerReloader" | "addReloadListener"
        ) {
            let has_explicit_id = r
                .descriptor
                .starts_with("(Lnet/minecraft/resources/Identifier;");
            let (id, listener, invokes_dependencies) = if has_explicit_id {
                let Some(id) =
                    (match id_argument(args.first(), "The listener identifier should not be null.")
                    {
                        Ok(id) => id,
                        Err(error) => return Some(Err(error)),
                    })
                else {
                    return None;
                };
                let Some(listener) = args.get(1).cloned() else {
                    return None;
                };
                if matches!(listener, Value::Ref(None)) {
                    return Some(Err(null_pointer("The listener should not be null.")));
                }
                (id, listener, false)
            } else {
                let Some(listener) = args.first().cloned() else {
                    return None;
                };
                if matches!(listener, Value::Ref(None)) {
                    return Some(Err(null_pointer(
                        "Cannot invoke \"net.fabricmc.fabric.api.resource.IdentifiableResourceReloadListener.getFabricId()\" because \"listener\" is null",
                    )));
                }
                let Some(class) = crate::runtime::jar_object::object_class(&listener).map(str::to_owned)
                else {
                    return None;
                };
                let id_value = match runtime.invoke(
                    &class,
                    "getFabricId",
                    "()Lnet/minecraft/resources/Identifier;",
                    Some(listener.clone()),
                    &[],
                ) {
                    Ok(value) => value,
                    Err(error) => return Some(Err(error)),
                };
                let Some(id) = (match id_argument(
                    Some(&id_value),
                    "The listener identifier should not be null.",
                ) {
                    Ok(id) => id,
                    Err(error) => return Some(Err(error)),
                }) else {
                    return None;
                };
                (id, listener, true)
            };
            let duplicate_listener = format!(
                "Resource listener with ID {id} already in resource listener set with ID {{old}}!"
            );
            if let Err(error) = register(
                runtime,
                &resource,
                &id,
                &listener,
                "java/lang/IllegalStateException",
                format!("Tried to register resource listener {id} twice!"),
                duplicate_listener,
            ) {
                return Some(Err(error));
            }
            if invokes_dependencies {
                let Some(class) = crate::runtime::jar_object::object_class(&listener).map(str::to_owned)
                else {
                    return None;
                };
                let deps = match invoke_dependency_method(runtime, &class, listener) {
                    Ok(value) => value,
                    Err(error) => return Some(Err(error)),
                };
                if matches!(deps, Some(Value::Ref(None))) {
                    return Some(Err(null_pointer(
                        "Cannot invoke \"java.util.Collection.forEach(java.util.function.Consumer)\" because the return value of \"net.fabricmc.fabric.api.resource.IdentifiableResourceReloadListener.getFabricDependencies()\" is null",
                    )));
                }
                let items = match deps {
                    // The interface's default: no dependencies.
                    None => Vec::new(),
                    Some(deps) => collection_items(runtime, &deps)?,
                };
                for dependency in items {
                    let Some(dependency) = (match id_argument(
                        Some(&dependency),
                        "The dependency identifier should not be null.",
                    ) {
                        Ok(id) => id,
                        Err(error) => return Some(Err(error)),
                    }) else {
                        return None;
                    };
                    if let Err(error) = add_order(
                        std::sync::Arc::make_mut(&mut runtime.static_fields),
                        &resource,
                        &dependency,
                        &id,
                    ) {
                        return Some(Err(error));
                    }
                }
            }
            return Some(Ok(Value::Void));
        }
        if r.name == "addListenerOrdering" {
            let Some(first) = (match id_argument(
                args.first(),
                "The first listener identifier should not be null.",
            ) {
                Ok(id) => id,
                Err(error) => return Some(Err(error)),
            }) else {
                return None;
            };
            let Some(second) = (match id_argument(
                args.get(1),
                "The second listener identifier should not be null.",
            ) {
                Ok(id) => id,
                Err(error) => return Some(Err(error)),
            }) else {
                return None;
            };
            return Some(
                add_order(
                    std::sync::Arc::make_mut(&mut runtime.static_fields),
                    &resource,
                    &first,
                    &second,
                )
                .map(|_| Value::Void),
            );
        }
        return None;
    }
    if crate::runtime::host_game_event::fired_event(receiver)
        == Some(crate::runtime::events::GameEvent::ClientReloadListeners)
    {
        if r.name == "addListener" {
            let Some(id) =
                (match id_argument(args.first(), "The listener identifier should not be null.") {
                    Ok(id) => id,
                    Err(error) => return Some(Err(error)),
                })
            else {
                return None;
            };
            let Some(listener) = args.get(1).cloned() else {
                return None;
            };
            if matches!(listener, Value::Ref(None)) {
                return Some(Err(null_pointer("The listener should not be null.")));
            }
            return Some(register(
                runtime,
                "neoforge-client",
                &id,
                &listener,
                "java/lang/IllegalArgumentException",
                format!("Attempted to register two reload listeners for the same key: {id}"),
                format!("Attempted to register two reload listeners for the same key: {id}"),
            ));
        }
        if r.name == "addDependency" {
            let Some(first) = (match id_argument(
                args.first(),
                "The first listener identifier should not be null.",
            ) {
                Ok(id) => id,
                Err(error) => return Some(Err(error)),
            }) else {
                return None;
            };
            let Some(second) = (match id_argument(
                args.get(1),
                "The second listener identifier should not be null.",
            ) {
                Ok(id) => id,
                Err(error) => return Some(Err(error)),
            }) else {
                return None;
            };
            for id in [&first, &second] {
                if !runtime
                    .static_fields
                    .contains_key(&state_key("neoforge-client", id))
                {
                    return Some(Err(duplicate(
                        "java/lang/IllegalArgumentException",
                        format!("Unknown reload listener: {id}"),
                    )));
                }
            }
            return Some(
                add_order(
                    std::sync::Arc::make_mut(&mut runtime.static_fields),
                    "neoforge-client",
                    &first,
                    &second,
                )
                .map(|_| Value::Void),
            );
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_models_reload_key_is_one_object_under_both_of_its_names() {
        const LEGACY: &str = "net/fabricmc/fabric/api/resource/ResourceReloadListenerKeys";
        const CLIENT: &str =
            "net/fabricmc/fabric/api/resource/v1/reloader/ResourceReloaderKeys$Client";
        const ID: &str = "Lnet/minecraft/resources/Identifier;";
        let field = |owner: &str, name: &str| MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: ID.into(),
        };
        let mut host = StdHost::with_counted_history();
        for owner in [LEGACY, CLIENT] {
            let value = host.get_static(&field(owner, "MODELS")).unwrap();
            let Value::Host(handle) = &value else {
                panic!("{owner}: {value:?}");
            };
            // One kind and one key, canonical: one object. A made Identifier is another kind.
            assert!(handle.kind() == HostKind::FabricStaticIdentifier);
            assert_eq!(handle.key(), "minecraft:models");
            assert!(handle.canonical() && host.is_strongly_reachable_handle(handle));
        }
        assert!(host.unknown_host_calls().is_empty());

        // The exact field only.
        assert!(static_field(LEGACY, "MODELS", "Ljava/lang/Object;").is_none());
        assert!(static_field(CLIENT, "MODELS", "Ljava/lang/Object;").is_none());
        // The legacy class's other keys are not modelled, and each read still counts.
        for name in ["SOUNDS", "FONTS", "LANGUAGES", "TEXTURES", "FUNCTIONS"] {
            let _ = host.get_static(&field(LEGACY, name));
            let counted = (format!("{LEGACY}#{name}{ID}"), 1);
            assert!(host.unknown_host_calls().contains(&counted), "{name}");
        }
        assert_eq!(host.unknown_host_calls().len(), 5);
    }

    #[test]
    fn a_helper_names_the_loader_of_its_own_pack_type() {
        for name in ["CLIENT_RESOURCES", "SERVER_DATA"] {
            let pack = Value::Ref(Some(format!(
                "enum/net/minecraft/server/packs/PackType/{name}"
            )));
            let loader = helper_loader(&helper(&pack).unwrap());
            assert!(loader.is_some());
            assert_eq!(loader, crate::runtime::host_fabric_runtime::resource_loader(&pack));
            // Only a helper has one.
            assert_eq!(helper_loader(&loader.unwrap()), None);
        }
        assert_eq!(helper_loader(&Value::Ref(None)), None);
    }

    #[test]
    fn converter_null_prefix_and_unqualified_handles_count() {
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        let factory = MethodRef {
            owner: CONVERTER.into(),
            name: "json".into(),
            descriptor: "(Ljava/lang/String;)Lnet/minecraft/resources/FileToIdConverter;".into(),
        };
        assert!(matches!(
            host.invoke(&factory, &[Value::Ref(None)]),
            Err(NativeError::UnknownHostCall(_))
        ));
        let receiver = converter("foo");
        for name in [
            "fileToId",
            "idToFile",
            "prefixMatches",
            "extensionMatches",
            "matches",
        ] {
            let result = if name.ends_with("File") || name.ends_with("Id") {
                "Lnet/minecraft/resources/Identifier;"
            } else {
                "Z"
            };
            let call = MethodRef {
                owner: CONVERTER.into(),
                name: name.into(),
                descriptor: format!("(Lnet/minecraft/resources/Identifier;){result}"),
            };
            let malformed = Value::Host(HostRef::new(HostKind::Identifier, "foo/file.json"));
            assert!(matches!(
                host.invoke_instance(&call, &receiver, &[malformed]),
                Err(NativeError::UnknownHostCall(_))
            ));
        }
        assert_eq!(host.unknown_host_call_count(), 6);
    }

    #[test]
    fn a_constructed_converter_uses_both_of_its_components() {
        let made = converter_of("textures", ".png");
        let Value::Host(ref handle) = made else {
            unreachable!()
        };
        assert_eq!(handle.file_converter_parts(), Some(("textures", ".png")));
        let text = |v: Value| crate::runtime::host_ids::identifier_key(&v).map(str::to_owned);
        let file = id_transform(
            handle,
            &crate::runtime::host_ids::identifier_of_text("demo:a/b"),
            true,
        )
        .ok()
        .unwrap();
        assert_eq!(text(file.clone()).as_deref(), Some("demo:textures/a/b.png"));
        assert_eq!(
            id_transform(handle, &file, false).ok().and_then(text),
            Some("demo:a/b".into())
        );
        // `json(prefix)` runs this constructor with ".json".
        assert_eq!(converter_of("textures", ".json"), converter("textures"));
        assert_ne!(made, converter("textures"));
        // Listing resources is not modelled, whoever made the record.
        let mut host = StdHost::with_counted_history();
        for name in ["listMatchingResources", "listMatchingResourceStacks"] {
            let call = MethodRef {
                owner: CONVERTER.into(),
                name: name.into(),
                descriptor:
                    "(Lnet/minecraft/server/packs/resources/ResourceManager;)Ljava/util/Map;".into(),
            };
            assert!(host_instance_call(&mut host, &call, &made, &[Value::Ref(None)]).is_none());
        }
    }

    #[test]
    fn converter_transformations_follow_java_bytecode() {
        let converter = converter("textures");
        let Value::Host(ref handle) = converter else {
            unreachable!()
        };
        let id = crate::runtime::host_ids::identifier_of_text("demo:foo/bar");
        assert_eq!(
            id_transform(handle, &id, true)
                .ok()
                .and_then(|v| crate::runtime::host_ids::identifier_key(&v).map(str::to_owned)),
            Some("demo:textures/foo/bar.json".into())
        );
        assert_eq!(
            id_transform(
                handle,
                &crate::runtime::host_ids::identifier_of_text("demo:textures/foo/bar.json"),
                false
            )
            .ok()
            .and_then(|v| crate::runtime::host_ids::identifier_key(&v).map(str::to_owned)),
            Some("demo:foo/bar".into())
        );
        let mut host = StdHost::new();
        let call = MethodRef {
            owner: CONVERTER.into(),
            name: "fileToId".into(),
            descriptor:
                "(Lnet/minecraft/resources/Identifier;)Lnet/minecraft/resources/Identifier;".into(),
        };
        assert!(
            host.invoke_instance(
                &call,
                &converter,
                &[crate::runtime::host_ids::identifier_of_text(
                    "demo:textures/foo.json"
                )]
            )
            .is_ok()
        );
    }
}

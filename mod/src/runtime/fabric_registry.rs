//! Mod-defined registries: `ResourceKey.createRegistryKey` and Fabric's
//! `FabricRegistryBuilder`.
//!
//! A library that adds its own registry builds the key, hands it to
//! `FabricRegistryBuilder.create*(key)...buildAndRegister()`, and binds the
//! result before anything reads it (Collector's Album's card types). The
//! registry the builder answers is a `Registry` handle keyed by the id
//! (`host_registry.rs`), the one later `Registry.register` calls name.
//!
//! A builder is a handle too (`HostKind::RegistryBuilder`, #177 review B1):
//! its key holds the registry `buildAndRegister()` answers, as the runtime
//! made it, so a jar `String` spelled like the builder's old text
//! (`fabric-registry-builder/1minecraft:item`) is no builder. Its cast to
//! `FabricRegistryBuilder` throws (`host_registry::retired_marker`), and a
//! builder call on anything but a handle is counted.

use super::*;

pub(crate) const BUILDER: &str = "net/fabricmc/fabric/api/event/registry/FabricRegistryBuilder";

/// The `<namespace>:<path>` an `Identifier`, a registry key or a `Registry`
/// names.
fn registry_id(value: &Value) -> Option<String> {
    crate::runtime::host_ids::named_id(value)
        .or_else(|| crate::runtime::host_registry::registry_id(value).map(str::to_owned))
}

/// A builder whose `buildAndRegister()` answers `registry`. Two builders are
/// two objects (`FabricRegistryBuilder` keeps `Object.equals`): never
/// canonical, so `==` is known only for the same handle (a fluent setter's
/// `this`).
pub(crate) fn builder(registry: Value) -> Value {
    Value::Host(HostRef::of_values(HostKind::RegistryBuilder, &[registry]))
}

/// `from(registry)` for a `MappedRegistry` the jar built itself, whose
/// object the host cannot hand back: the builder answers the `Registry`
/// handle for its id instead, a stand-in `buildAndRegister()` counts (#182
/// P4: Java answers the very object, `getfield registry; areturn` @69–72, so
/// `== mine` would be silently `false`).
pub(crate) fn stand_in_builder(registry: Value) -> Value {
    Value::Host(HostRef::of_values(
        HostKind::RegistryBuilder,
        &[registry, Value::Int(1)],
    ))
}

/// The registry a builder handle will answer, and whether it stands in for
/// a jar's own object; `None` for anything else.
fn built(receiver: &Value) -> Option<(Value, bool)> {
    match receiver {
        Value::Host(handle) if handle.kind() == HostKind::RegistryBuilder => {
            let mut values = handle.values()?.into_iter();
            Some((values.next()?, values.next().is_some()))
        }
        _ => None,
    }
}

pub(crate) fn static_call(r: &MethodRef, args: &[Value]) -> Option<Result<Value, NativeError>> {
    if r.owner == "net/fabricmc/fabric/api/attachment/v1/AttachmentSyncPredicate"
        && r.descriptor == "()Lnet/fabricmc/fabric/api/attachment/v1/AttachmentSyncPredicate;"
        && matches!(r.name.as_str(), "all" | "targetOnly" | "allButTarget")
        && args.is_empty()
    {
        return Some(Ok(Value::Host(HostRef::new(
            HostKind::JarObject,
            format!("attachment-sync-predicate/{}", r.name),
        ))));
    }
    match (r.owner.as_str(), r.name.as_str()) {
        // Vanilla 26.3 tag data uses tags/<registry path>, including
        // tags/worldgen/biome. Fabric registry sync 8.0.7's RegistriesMixin
        // leaves minecraft paths intact but prefixes other paths with their
        // namespace. Without evidence of that mixin, count custom keys.
        ("net/minecraft/core/registries/Registries", "tagsDirPath")
            if r.descriptor == "(Lnet/minecraft/resources/ResourceKey;)Ljava/lang/String;" =>
        {
            let [key] = args else { return None };
            let (registry, id) = host_ids::resource_key_parts(key)?;
            if registry != "minecraft:root" || !vanilla_registries::is_known_registry_key(&id) {
                return None;
            }
            let path = id.strip_prefix("minecraft:")?;
            Some(Ok(Value::Ref(Some(format!("tags/{path}")))))
        }
        ("net/minecraft/resources/ResourceKey", "createRegistryKey")
            if r.descriptor
                == "(Lnet/minecraft/resources/Identifier;)Lnet/minecraft/resources/ResourceKey;" =>
        {
            let id = registry_id(args.first()?)?;
            Some(Ok(crate::runtime::host_ids::registry_key_of(&id)))
        }
        // `create` builds a `MappedRegistry`, `createDefaulted` a
        // `DefaultedMappedRegistry` (fabric-registry-sync 8.0.4), and `from`
        // wraps the registry it is given, which `buildAndRegister` answers
        // (@69–72: `getfield registry; areturn`).
        (BUILDER, "create" | "createSimple" | "createDefaulted" | "from")
            if r.descriptor.ends_with(&format!(")L{BUILDER};")) =>
        {
            let arg = args.first()?;
            let registry = match r.name.as_str() {
                // A registry the jar built itself (`new MappedRegistry`) is
                // `library_dispatch.rs`'s.
                "from" => crate::runtime::host_registry::registry_id(arg).map(|_| arg.clone())?,
                "createDefaulted" => crate::runtime::host_registry::built_registry(
                    crate::runtime::host_registry::DEFAULTED_MAPPED,
                    &registry_id(arg)?,
                ),
                _ => crate::runtime::host_registry::built_registry(
                    crate::runtime::host_registry::MAPPED,
                    &registry_id(arg)?,
                ),
            };
            Some(Ok(builder(registry)))
        }
        _ => None,
    }
}

pub(crate) fn instance_call(
    host: &mut StdHost,
    r: &MethodRef,
    receiver: &Value,
    args: &[Value],
) -> Option<Result<Value, NativeError>> {
    if r.owner == "net/fabricmc/fabric/api/attachment/v1/AttachmentSyncPredicate"
        && r.name == "test"
    {
        let marker = crate::runtime::jar_object::instance_key(receiver)?;
        let same = match (args.first()?, args.get(1)?) {
            (Value::Host(a), Value::Host(b)) => a.same_object(b)?,
            (Value::Ref(None), Value::Ref(None)) => true,
            _ => return None,
        };
        let result = if marker.ends_with("/all") {
            true
        } else if marker.ends_with("/targetOnly") {
            same
        } else if marker.ends_with("/allButTarget") {
            !same
        } else {
            return None;
        };
        return Some(Ok(Value::Int(result as i32)));
    }
    if r.owner != BUILDER {
        return None;
    }
    // A builder only the runtime made: anything else (a String spelled like
    // the old text) is counted.
    let Some((registry, stand_in)) = built(receiver) else {
        return Some(host.unknown_host_call(r));
    };
    match r.name.as_str() {
        // Fluent setters answer the builder itself.
        _ if r.descriptor.ends_with(&format!(")L{BUILDER};")) => Some(Ok(receiver.clone())),
        "buildAndRegister" => {
            // from(BuiltInRegistries.REGISTRY) cannot establish a jar-owned
            // registry or prove a successful registration of the root itself.
            if host_registry::is_root_registry(&registry) {
                return Some(host.unknown_host_call(r));
            }
            // A registry the jar built holds only what the jar registers
            // into it: its walk is exact (`registry_contents.rs`). A vanilla
            // one handed to `from` holds the game's entries too.
            if let Some(id) = crate::runtime::host_registry::registry_id(&registry)
                && !crate::runtime::vanilla_registries::is_built_in(id)
            {
                host.jar_registries.insert(id.to_owned());
            }
            if stand_in && let Err(error) = host.unknown_host_call(r) {
                return Some(Err(error));
            }
            Some(Ok(registry))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_dir_path_uses_the_vanilla_registry_key() {
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        let mut method = MethodRef {
            owner: "net/minecraft/core/registries/Registries".into(),
            name: "tagsDirPath".into(),
            descriptor: "(Lnet/minecraft/resources/ResourceKey;)Ljava/lang/String;".into(),
        };
        for (name, expected) in [
            ("BLOCK", "tags/block"),
            ("ITEM", "tags/item"),
            ("ENCHANTMENT", "tags/enchantment"),
            ("ENTITY_TYPE", "tags/entity_type"),
            ("BIOME", "tags/worldgen/biome"),
        ] {
            let key = host
                .get_static(&MethodRef {
                    owner: method.owner.clone(),
                    name: name.into(),
                    descriptor: "Lnet/minecraft/resources/ResourceKey;".into(),
                })
                .unwrap();
            assert_eq!(
                host.invoke(&method, &[key]).unwrap(),
                Value::Ref(Some(expected.into()))
            );
        }
        assert_eq!(host.unknown_host_call_count(), 0);

        let block = host_ids::registry_key_of("minecraft:block");
        for args in [
            vec![],
            vec![block.clone(), block.clone()],
            vec![Value::Ref(None)],
            vec![Value::Ref(Some("minecraft:block".into()))],
            vec![host_ids::identifier_of_text("minecraft:block")],
            vec![host_ids::resource_key_named(
                "minecraft:item",
                "minecraft:block",
            )],
            vec![host_ids::registry_key_of("custom:block")],
        ] {
            assert!(matches!(
                host.invoke(&method, &args),
                Err(NativeError::UnknownHostCall(_))
            ));
        }
        method.descriptor = "(Ljava/lang/Object;)Ljava/lang/String;".into();
        assert!(matches!(
            host.invoke(&method, &[block]),
            Err(NativeError::UnknownHostCall(_))
        ));
        assert_eq!(host.unknown_host_call_count(), 8);
    }
}

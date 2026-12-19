//! Registry lookup calls used while a mod resolves its registry by key.

use crate::runtime::{MethodRef, NativeError, StdHost, Value, host_ids, host_registry};

impl StdHost {
    /// Only installed from the verified Fabric <clinit> plan. These
    /// registries have known identity, but their contents are not assumed.
    pub fn install_root_additions(&mut self, ids: &[&str]) {
        self.root_additions = ids.iter().map(|id| (*id).to_owned()).collect();
    }

    pub fn is_registry_root(value: &Value) -> bool {
        host_registry::is_root_registry(value)
    }

    /// Before any subsequent root writes, byId agrees with bootstrap
    /// order. Never substitute the alphabetical field table or a set of
    /// registry ids for that walk.
    pub fn initial_registry_values(&self, root: &Value) -> Option<Vec<Value>> {
        use crate::runtime::vanilla_registries::{ROOT_ORDER, registry_id};
        if !host_registry::is_root_registry(root)
            || !self.jar_registries.is_empty()
            || !self.simple_registries.is_empty()
            || self
                .registrations
                .iter()
                .any(|r| r.registry == "minecraft:root")
        {
            return None;
        }
        let mut values = ROOT_ORDER
            .iter()
            .map(|field| {
                registry_id("net/minecraft/core/registries/BuiltInRegistries", field)
                    .map(host_registry::registry)
            })
            .collect::<Option<Vec<_>>>()?;
        values.extend(
            self.root_additions
                .iter()
                .map(|id| host_registry::built_registry(host_registry::MAPPED, id)),
        );
        Some(values)
    }
}

pub(crate) fn instance_call(
    host: &mut StdHost,
    r: &MethodRef,
    receiver: &Value,
    args: &[Value],
) -> Option<Result<Value, NativeError>> {
    if !host_registry::is_root_registry(receiver) {
        if r.name == "getOptional"
            && r.descriptor == "(Lnet/minecraft/resources/ResourceKey;)Ljava/util/Optional;"
            && crate::runtime::registry_contents::is_registry_owner(&r.owner)
            && host_registry::registry_id(receiver).is_none()
        {
            return Some(host.unknown_host_call(r));
        }
        return None;
    }
    // The root itself isn't an entry. Its retained key is not captured
    // in the static Registries table, so we cannot preserve its identity.
    if r.name == "key" && r.descriptor == "()Lnet/minecraft/resources/ResourceKey;" {
        return Some(host.unknown_host_call(r));
    }
    // Only positive lookups in the captured built-in table. Registries.X
    // also names data-driven registries. Neither table establishes absence
    // of other registrations or the order of a root walk.
    let (optional, keyed) = match (r.name.as_str(), r.descriptor.as_str()) {
        ("getOptional", "(Lnet/minecraft/resources/ResourceKey;)Ljava/util/Optional;") => {
            (true, true)
        }
        ("getOptional", "(Lnet/minecraft/resources/Identifier;)Ljava/util/Optional;") => {
            (true, false)
        }
        ("getValue", "(Lnet/minecraft/resources/ResourceKey;)Ljava/lang/Object;") => (false, true),
        ("getValue", "(Lnet/minecraft/resources/Identifier;)Ljava/lang/Object;") => (false, false),
        _ => return None,
    };
    let [arg] = args else {
        return Some(host.unknown_host_call(r));
    };
    if !matches!(
        r.owner.as_str(),
        "net/minecraft/core/Registry"
            | "net/minecraft/core/WritableRegistry"
            | "net/minecraft/core/MappedRegistry"
    ) || keyed != host_ids::is_resource_key(arg)
    {
        return Some(host.unknown_host_call(r));
    }
    let Some(id) = host_ids::named_id(arg) else {
        return Some(host.unknown_host_call(r));
    };
    if host
        .observed_registry_entry("minecraft:root", &id)
        .is_some()
    {
        return Some(host.unknown_host_call(r));
    }
    let registry = if crate::runtime::vanilla_registries::is_built_in(&id) {
        host_registry::registry(&id)
    } else if host.root_additions.contains(&id) {
        host_registry::built_registry(host_registry::MAPPED, &id)
    } else if let Some(entry) = host.simple_registry(&id) {
        if keyed && entry.key != *arg {
            return Some(host.unknown_host_call(r));
        }
        entry.registry.clone()
    } else {
        return Some(host.unknown_host_call(r));
    };
    Some(Ok(if optional {
        crate::runtime::host_optional::optional_wrap(registry)
    } else {
        registry
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::Host;

    #[test]
    fn initial_root_appends_verified_additions_in_order_and_rejects_later_growth() {
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        let root = host_registry::root_registry();
        let vanilla = host.initial_registry_values(&root).unwrap();
        assert_eq!(vanilla.len(), 95);
        assert!(
            host.initial_registry_values(&host_registry::built_registry(
                host_registry::MAPPED,
                "minecraft:root"
            ))
            .is_none()
        );
        host.install_root_additions(&["repurposed_structures:json_conditions"]);
        let values = host.initial_registry_values(&root).unwrap();
        assert_eq!(values[..95], vanilla);
        assert_eq!(values.len(), 96);
        let lookup = MethodRef {
            owner: "net/minecraft/core/Registry".into(),
            name: "getValue".into(),
            descriptor: "(Lnet/minecraft/resources/Identifier;)Ljava/lang/Object;".into(),
        };
        let id = host_ids::identifier_of_text("repurposed_structures:json_conditions");
        assert_eq!(
            host.invoke_linked_instance(&lookup, &root, &[id]).unwrap(),
            values[95]
        );
        host.jar_registries.insert("example:later".to_owned());
        assert!(host.initial_registry_values(&root).is_none());
    }

    #[test]
    fn root_and_same_named_jar_registry_do_not_share_entries() {
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        let method = |name: &str, descriptor: &str| MethodRef {
            owner: "net/minecraft/core/Registry".into(),
            name: name.into(),
            descriptor: descriptor.into(),
        };
        let root = host_registry::root_registry();
        let custom = host_registry::built_registry(host_registry::MAPPED, "minecraft:root");
        let id = host_ids::identifier_of_text("demo:example");
        let key = host_ids::registry_key_of("demo:example");
        let value = host_registry::registry("minecraft:item");
        let register = method(
            "register",
            "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/Identifier;Ljava/lang/Object;)Ljava/lang/Object;",
        );
        let for_holder = method(
            "registerForHolder",
            "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/Identifier;Ljava/lang/Object;)Lnet/minecraft/core/Holder$Reference;",
        );
        for write in [&register, &for_holder] {
            assert!(matches!(
                host.invoke(write, &[root.clone(), id.clone(), value.clone()]),
                Err(NativeError::UnknownHostCall(_))
            ));
        }
        assert!(host.registrations().is_empty());
        host.invoke(&register, &[custom.clone(), id.clone(), value.clone()])
            .unwrap();
        let contains = method("containsKey", "(Lnet/minecraft/resources/Identifier;)Z");
        assert_eq!(
            host.invoke_linked_instance(&contains, &custom, std::slice::from_ref(&id))
                .unwrap(),
            Value::Int(1)
        );
        assert!(matches!(
            host.invoke_linked_instance(&contains, &root, std::slice::from_ref(&id)),
            Err(NativeError::UnknownHostCall(_))
        ));
        for (read, arg) in [
            (
                method(
                    "get",
                    "(Lnet/minecraft/resources/Identifier;)Ljava/util/Optional;",
                ),
                id,
            ),
            (
                method(
                    "getValueOrThrow",
                    "(Lnet/minecraft/resources/ResourceKey;)Ljava/lang/Object;",
                ),
                key,
            ),
            (
                method(
                    "getKey",
                    "(Ljava/lang/Object;)Lnet/minecraft/resources/Identifier;",
                ),
                value.clone(),
            ),
            (
                method("getResourceKey", "(Ljava/lang/Object;)Ljava/util/Optional;"),
                value.clone(),
            ),
            (
                method(
                    "wrapAsHolder",
                    "(Ljava/lang/Object;)Lnet/minecraft/core/Holder;",
                ),
                value,
            ),
        ] {
            assert!(
                matches!(
                    host.invoke_instance(&read, &root, &[arg]),
                    Err(NativeError::UnknownHostCall(_))
                ),
                "{}",
                read.name
            );
        }
        assert!(matches!(
            host.invoke_instance(
                &method("key", "()Lnet/minecraft/resources/ResourceKey;"),
                &root,
                &[]
            ),
            Err(NativeError::UnknownHostCall(_))
        ));
        assert_eq!(host.unknown_host_call_count(), 9);
    }

    #[test]
    fn fabric_entry_events_follow_registry_identity() {
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        let event = MethodRef {
            owner: "net/fabricmc/fabric/api/event/registry/RegistryEntryAddedCallback".into(),
            name: "event".into(),
            descriptor: "(Lnet/minecraft/core/Registry;)Lnet/fabricmc/fabric/api/event/Event;"
                .into(),
        };
        let root = host_registry::root_registry();
        let custom = host_registry::built_registry(host_registry::MAPPED, "minecraft:root");
        let root_event = host.invoke(&event, std::slice::from_ref(&root)).unwrap();
        assert_eq!(root_event, host.invoke(&event, &[root]).unwrap());
        assert_ne!(root_event, host.invoke(&event, &[custom]).unwrap());
        assert_ne!(
            root_event,
            host.invoke(&event, &[host_registry::registry("minecraft:item")])
                .unwrap()
        );
        assert_eq!(host.unknown_host_call_count(), 0);
        assert!(matches!(
            host.invoke(&event, &[Value::Ref(Some("3minecraft:root".into()))]),
            Err(NativeError::UnknownHostCall(_))
        ));
    }

    #[test]
    fn root_lookup_returns_only_proven_built_in_registries() {
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        let built_in = |name: &str, descriptor: &str| MethodRef {
            owner: "net/minecraft/core/registries/BuiltInRegistries".into(),
            name: name.into(),
            descriptor: descriptor.into(),
        };
        let method = |name: &str, descriptor: &str| MethodRef {
            owner: "net/minecraft/core/Registry".into(),
            name: name.into(),
            descriptor: descriptor.into(),
        };
        let root = host
            .get_static(&built_in("REGISTRY", "Lnet/minecraft/core/Registry;"))
            .unwrap();
        let item = host
            .get_static(&built_in("ITEM", "Lnet/minecraft/core/DefaultedRegistry;"))
            .unwrap();
        let by_key = method(
            "getOptional",
            "(Lnet/minecraft/resources/ResourceKey;)Ljava/util/Optional;",
        );
        let by_id = method(
            "getValue",
            "(Lnet/minecraft/resources/Identifier;)Ljava/lang/Object;",
        );
        let key = host
            .invoke_instance(
                &method("key", "()Lnet/minecraft/resources/ResourceKey;"),
                &item,
                &[],
            )
            .unwrap();
        let optional = host.invoke_instance(&by_key, &root, &[key]).unwrap();
        assert_eq!(
            crate::runtime::host_optional::optional_present(&optional),
            Some(item.clone())
        );
        let id = host_ids::identifier_of_text("minecraft:item");
        assert_eq!(
            host.invoke_instance(&by_id, &root, std::slice::from_ref(&id))
                .unwrap(),
            item
        );
        assert_eq!(host.unknown_host_call_count(), 0);

        for invalid in [
            host_ids::registry_key_of("minecraft:root"),
            host_ids::registry_key_of("minecraft:worldgen/biome"),
            host_ids::registry_key_of("custom:example"),
            host_ids::resource_key_named("minecraft:block", "minecraft:item"),
            id,
            Value::Ref(Some("minecraft:item".into())),
        ] {
            assert!(matches!(
                host.invoke_instance(&by_key, &root, &[invalid]),
                Err(NativeError::UnknownHostCall(_))
            ));
        }
        assert!(matches!(
            host.invoke_instance(
                &by_id,
                &root,
                &[host_ids::identifier_of_text("custom:example")]
            ),
            Err(NativeError::UnknownHostCall(_))
        ));
        assert!(matches!(
            host.invoke_instance(&method("stream", "()Ljava/util/stream/Stream;"), &root, &[]),
            Err(NativeError::UnknownHostCall(_))
        ));
        assert!(matches!(
            host.get_static(&built_in(
                "REGISTRY",
                "Lnet/minecraft/resources/ResourceKey;"
            )),
            Err(NativeError::UnknownHostCall(_))
        ));
        let custom = host_registry::built_registry(host_registry::MAPPED, "minecraft:root");
        assert_ne!(root, custom);
        assert!(matches!(
            host.invoke_instance(
                &by_key,
                &custom,
                &[host_ids::registry_key_of("minecraft:item")]
            ),
            Err(NativeError::UnknownHostCall(_))
        ));
        host.jar_registries.insert("minecraft:root".into());
        assert!(matches!(
            host.invoke_instance(&method("iterator", "()Ljava/util/Iterator;"), &root, &[]),
            Err(NativeError::UnknownHostCall(_))
        ));
        assert_eq!(host.unknown_host_call_count(), 11);
    }
}

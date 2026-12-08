//! NeoForge's own registry constants and registry keys (`NeoForgeRegistries` and
//! `NeoForgeRegistries$Keys`, NeoForge 26.3.0.101).
//!
//! Every entry was checked against `neoforge-26.3.0.101-universal.jar` +
//! `minecraft-server-patched-26.3.0.101.jar` under `unshare -rn` (`OracleNeoForge`, 2026-12-08):
//! - All 12 `NeoForgeRegistries$Keys` fields are interned `ResourceKey[minecraft:root / <id>]`
//!   handles (`ResourceKey.createRegistryKey(Identifier.fromNamespaceAndPath("neoforge", path))`).
//! - All 10 `NeoForgeRegistries` fields are `Registry` handles (`ClassRule::Unknown`, `Registry`
//!   interface closure, identity `equals`, distinct objects with zero aliasing) whose `key()` is
//!   identical (`==`) to the corresponding `NeoForgeRegistries$Keys` constant.
//! - Any other field name or descriptor returns `None` and stays counted.

use crate::runtime::{MethodRef, Value, host_ids, host_registry};

const REGISTRIES: &str = "net/neoforged/neoforge/registries/NeoForgeRegistries";
const KEYS: &str = "net/neoforged/neoforge/registries/NeoForgeRegistries$Keys";
const REGISTRY_DESC: &str = "Lnet/minecraft/core/Registry;";
const KEY_DESC: &str = "Lnet/minecraft/resources/ResourceKey;";

/// All 10 `public static final Registry` fields declared on `NeoForgeRegistries`
/// in NeoForge 26.3.0.101, paired with their exact registry id.
const REGISTRY_FIELDS: &[(&str, &str)] = &[
    ("ENTITY_DATA_SERIALIZERS", "neoforge:entity_data_serializers"),
    (
        "GLOBAL_LOOT_MODIFIER_SERIALIZERS",
        "neoforge:global_loot_modifier_serializers",
    ),
    (
        "BIOME_MODIFIER_SERIALIZERS",
        "neoforge:biome_modifier_serializers",
    ),
    (
        "STRUCTURE_MODIFIER_SERIALIZERS",
        "neoforge:structure_modifier_serializers",
    ),
    ("FLUID_TYPES", "neoforge:fluid_type"),
    ("HOLDER_SET_TYPES", "neoforge:holder_set_type"),
    ("INGREDIENT_TYPES", "neoforge:ingredient_serializer"),
    ("FLUID_INGREDIENT_TYPES", "neoforge:fluid_ingredient_type"),
    ("CONDITION_SERIALIZERS", "neoforge:condition_codecs"),
    (
        "ATTACHMENT_TYPES",
        crate::runtime::neoforge_attachments::ATTACHMENT_TYPES_REGISTRY,
    ),
];

/// All 12 `public static final ResourceKey` fields declared on `NeoForgeRegistries$Keys`
/// in NeoForge 26.3.0.101, paired with their exact registry id.
const KEY_FIELDS: &[(&str, &str)] = &[
    ("ENTITY_DATA_SERIALIZERS", "neoforge:entity_data_serializers"),
    (
        "GLOBAL_LOOT_MODIFIER_SERIALIZERS",
        "neoforge:global_loot_modifier_serializers",
    ),
    (
        "BIOME_MODIFIER_SERIALIZERS",
        "neoforge:biome_modifier_serializers",
    ),
    (
        "STRUCTURE_MODIFIER_SERIALIZERS",
        "neoforge:structure_modifier_serializers",
    ),
    ("FLUID_TYPES", "neoforge:fluid_type"),
    ("HOLDER_SET_TYPES", "neoforge:holder_set_type"),
    ("INGREDIENT_TYPES", "neoforge:ingredient_serializer"),
    ("FLUID_INGREDIENT_TYPES", "neoforge:fluid_ingredient_type"),
    ("CONDITION_CODECS", "neoforge:condition_codecs"),
    (
        "ATTACHMENT_TYPES",
        crate::runtime::neoforge_attachments::ATTACHMENT_TYPES_REGISTRY,
    ),
    ("BIOME_MODIFIERS", "neoforge:biome_modifier"),
    ("STRUCTURE_MODIFIERS", "neoforge:structure_modifier"),
];

/// Answer an allow-listed `NeoForgeRegistries` or `NeoForgeRegistries$Keys` static field,
/// or `None` for any other field or descriptor so the caller counts it.
pub(crate) fn static_field(r: &MethodRef) -> Option<Value> {
    match (r.owner.as_str(), r.descriptor.as_str()) {
        (REGISTRIES, REGISTRY_DESC) => REGISTRY_FIELDS
            .iter()
            .find_map(|&(name, id)| (name == r.name).then(|| host_registry::registry(id))),
        (KEYS, KEY_DESC) => KEY_FIELDS
            .iter()
            .find_map(|&(name, id)| (name == r.name).then(|| host_ids::registry_key_of(id))),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::{Host, StdHost};

    fn field(owner: &str, name: &str, descriptor: &str) -> MethodRef {
        MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        }
    }

    // Expected ids verified against neoforge-26.3.0.101-universal.jar +
    // minecraft-server-patched-26.3.0.101.jar under `unshare -rn` (OracleNeoForge, 2026-12-08).
    #[test]
    fn all_neoforge_registry_keys_are_exact_and_interned() {
        let mut seen = Vec::new();
        for &(name, id) in KEY_FIELDS {
            for side in ["SERVER", "CLIENT"] {
                let mut host = StdHost::new().with_environment_type(side);
                let val = host
                    .get_static(&field(KEYS, name, KEY_DESC))
                    .expect("key read succeeds");
                assert!(
                    host.unknown_host_calls().is_empty(),
                    "{name} on {side} counted: {:?}",
                    host.unknown_host_calls()
                );
                let expected = host_ids::registry_key_of(id);
                assert_eq!(val, expected, "{name}");
                assert_eq!(
                    host_ids::resource_key_parts(&val),
                    Some(("minecraft:root".into(), id.into()))
                );
                if side == "SERVER" {
                    seen.push((name, val));
                }
            }
        }
        assert_eq!(seen.len(), 12);
        // Zero pairwise aliasing.
        for i in 0..seen.len() {
            for j in (i + 1)..seen.len() {
                assert_ne!(
                    seen[i].1, seen[j].1,
                    "{} aliased {}",
                    seen[i].0, seen[j].0
                );
            }
        }
    }

    #[test]
    fn all_neoforge_registries_return_matching_key_and_stay_distinct() {
        let key_method = field(
            "net/minecraft/core/Registry",
            "key",
            "()Lnet/minecraft/resources/ResourceKey;",
        );
        let mut seen = Vec::new();
        for &(name, id) in REGISTRY_FIELDS {
            for side in ["SERVER", "CLIENT"] {
                let mut host = StdHost::new().with_environment_type(side);
                let reg = host
                    .get_static(&field(REGISTRIES, name, REGISTRY_DESC))
                    .expect("registry read succeeds");
                let key = host
                    .invoke_instance(&key_method, &reg, &[])
                    .expect("Registry#key() succeeds");
                assert!(
                    host.unknown_host_calls().is_empty(),
                    "{name} on {side} counted: {:?}",
                    host.unknown_host_calls()
                );
                let matching_key_field = if name == "CONDITION_SERIALIZERS" {
                    "CONDITION_CODECS"
                } else {
                    name
                };
                let key_const = host
                    .get_static(&field(KEYS, matching_key_field, KEY_DESC))
                    .expect("matching key constant");
                assert_eq!(key, key_const, "{name}.key() == Keys.{matching_key_field}");
                assert_eq!(key, host_ids::registry_key_of(id));
                if side == "SERVER" {
                    seen.push((name, reg));
                }
            }
        }
        assert_eq!(seen.len(), 10);
        for i in 0..seen.len() {
            for j in (i + 1)..seen.len() {
                assert_ne!(
                    seen[i].1, seen[j].1,
                    "{} aliased {}",
                    seen[i].0, seen[j].0
                );
            }
        }
    }

    #[test]
    fn unknown_fields_wrong_descriptors_and_membership_stay_counted() {
        let mut host = StdHost::new().with_environment_type("SERVER");
        // Non-existent / mismatched fields must count.
        for (owner, name, desc) in [
            (KEYS, "CONDITION_SERIALIZERS", KEY_DESC),
            (REGISTRIES, "CONDITION_CODECS", REGISTRY_DESC),
            (REGISTRIES, "BIOME_MODIFIERS", REGISTRY_DESC),
            (REGISTRIES, "STRUCTURE_MODIFIERS", REGISTRY_DESC),
            (REGISTRIES, "UNKNOWN", REGISTRY_DESC),
            (KEYS, "UNKNOWN", KEY_DESC),
            (REGISTRIES, "FLUID_TYPES", KEY_DESC),
            (KEYS, "FLUID_TYPES", REGISTRY_DESC),
        ] {
            let before = host.unknown_host_call_count();
            let _ = host.get_static(&field(owner, name, desc)).unwrap();
            assert_eq!(
                host.unknown_host_call_count(),
                before + 1,
                "{owner}#{name}:{desc} must be counted"
            );
        }

        // Unpopulated NeoForge registry membership must stay counted, never falsely false.
        let reg = host
            .get_static(&field(REGISTRIES, "FLUID_TYPES", REGISTRY_DESC))
            .unwrap();
        let before = host.unknown_host_call_count();
        let id = host_ids::identifier("minecraft", "water");
        let _ = host
            .invoke_instance(
                &field(
                    "net/minecraft/core/Registry",
                    "containsKey",
                    "(Lnet/minecraft/resources/Identifier;)Z",
                ),
                &reg,
                &[id],
            )
            .unwrap();
        assert_eq!(
            host.unknown_host_call_count(),
            before + 1,
            "NeoForge registry containsKey must stay counted"
        );
    }

    #[test]
    fn deferred_register_create_accepts_neoforge_keys_without_counting() {
        let mut host = StdHost::new().with_environment_type("SERVER");
        let create = field(
            "net/neoforged/neoforge/registries/DeferredRegister",
            "create",
            "(Lnet/minecraft/resources/ResourceKey;Ljava/lang/String;)Lnet/neoforged/neoforge/registries/DeferredRegister;",
        );
        let register = field(
            "net/neoforged/neoforge/registries/DeferredRegister",
            "register",
            "(Ljava/lang/String;Ljava/util/function/Supplier;)Lnet/neoforged/neoforge/registries/DeferredHolder;",
        );
        let get_key = field(
            "net/neoforged/neoforge/registries/DeferredHolder",
            "getKey",
            "()Lnet/minecraft/resources/ResourceKey;",
        );
        for (key_name, expected_reg) in [
            ("FLUID_TYPES", "neoforge:fluid_type"),
            ("ATTACHMENT_TYPES", "neoforge:attachment_types"),
            ("CONDITION_CODECS", "neoforge:condition_codecs"),
        ] {
            let key = host.get_static(&field(KEYS, key_name, KEY_DESC)).unwrap();
            let dr = host
                .invoke(&create, &[key, Value::Ref(Some("demo".into()))])
                .unwrap();
            let holder = host
                .invoke_instance(
                    &register,
                    &dr,
                    &[Value::Ref(Some("sample".into())), Value::Ref(None)],
                )
                .unwrap();
            let entry_key = host.invoke_instance(&get_key, &holder, &[]).unwrap();
            assert_eq!(
                entry_key,
                host_ids::resource_key_named(expected_reg, "demo:sample")
            );
        }
        assert!(
            host.unknown_host_calls().is_empty(),
            "{:?}",
            host.unknown_host_calls()
        );
    }
}

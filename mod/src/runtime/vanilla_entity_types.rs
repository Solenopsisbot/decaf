//! Vanilla Minecraft 26.3 entity type ids, generated from the real server jar.
//! Captured by oracle/EntityTypesCapture.java after SharedConstants.tryDetectVersion(); Bootstrap.bootStrap();

#[rustfmt::skip]
pub(crate) const ENTITY_TYPES: &[&str] = &[
    "minecraft:mangrove_boat",
    "minecraft:dolphin",
    "minecraft:trident",
    "minecraft:acacia_boat",
    "minecraft:pale_oak_chest_boat",
    "minecraft:item_frame",
    "minecraft:breeze",
    "minecraft:jungle_boat",
    "minecraft:phantom",
    "minecraft:text_display",
    "minecraft:wither_skeleton",
    "minecraft:nautilus",
    "minecraft:piglin_brute",
    "minecraft:end_crystal",
    "minecraft:splash_potion",
    "minecraft:area_effect_cloud",
    "minecraft:camel_husk",
    "minecraft:frog",
    "minecraft:experience_orb",
    "minecraft:endermite",
    "minecraft:armadillo",
    "minecraft:tadpole",
    "minecraft:dark_oak_boat",
    "minecraft:arrow",
    "minecraft:bee",
    "minecraft:lingering_potion",
    "minecraft:cow",
    "minecraft:bamboo_raft",
    "minecraft:hopper_minecart",
    "minecraft:dark_oak_chest_boat",
    "minecraft:spider",
    "minecraft:command_block_minecart",
    "minecraft:small_fireball",
    "minecraft:painting",
    "minecraft:cod",
    "minecraft:interaction",
    "minecraft:snow_golem",
    "minecraft:fishing_bobber",
    "minecraft:polar_bear",
    "minecraft:zombie_nautilus",
    "minecraft:furnace_minecart",
    "minecraft:acacia_chest_boat",
    "minecraft:wandering_trader",
    "minecraft:experience_bottle",
    "minecraft:hoglin",
    "minecraft:pillager",
    "minecraft:rabbit",
    "minecraft:magma_cube",
    "minecraft:allay",
    "minecraft:bat",
    "minecraft:camel",
    "minecraft:player",
    "minecraft:blaze",
    "minecraft:llama",
    "minecraft:cherry_boat",
    "minecraft:piglin",
    "minecraft:chicken",
    "minecraft:mannequin",
    "minecraft:slime",
    "minecraft:panda",
    "minecraft:armor_stand",
    "minecraft:donkey",
    "minecraft:skeleton",
    "minecraft:parrot",
    "minecraft:ender_dragon",
    "minecraft:shulker_bullet",
    "minecraft:salmon",
    "minecraft:glow_item_frame",
    "minecraft:llama_spit",
    "minecraft:snowball",
    "minecraft:tnt",
    "minecraft:skeleton_horse",
    "minecraft:item",
    "minecraft:elder_guardian",
    "minecraft:strider",
    "minecraft:ominous_item_spawner",
    "minecraft:cherry_chest_boat",
    "minecraft:goat",
    "minecraft:fox",
    "minecraft:mule",
    "minecraft:jungle_chest_boat",
    "minecraft:fireball",
    "minecraft:giant",
    "minecraft:zombie_villager",
    "minecraft:silverfish",
    "minecraft:sheep",
    "minecraft:happy_ghast",
    "minecraft:firework_rocket",
    "minecraft:guardian",
    "minecraft:husk",
    "minecraft:cat",
    "minecraft:creaking",
    "minecraft:iron_golem",
    "minecraft:zombie_horse",
    "minecraft:sniffer",
    "minecraft:dragon_fireball",
    "minecraft:bamboo_chest_raft",
    "minecraft:item_display",
    "minecraft:tropical_fish",
    "minecraft:egg",
    "minecraft:ender_pearl",
    "minecraft:poplar_boat",
    "minecraft:witch",
    "minecraft:wither",
    "minecraft:spruce_chest_boat",
    "minecraft:eye_of_ender",
    "minecraft:falling_block",
    "minecraft:zoglin",
    "minecraft:creeper",
    "minecraft:stray",
    "minecraft:illusioner",
    "minecraft:pufferfish",
    "minecraft:wither_skull",
    "minecraft:oak_chest_boat",
    "minecraft:poplar_chest_boat",
    "minecraft:shulker",
    "minecraft:turtle",
    "minecraft:spectral_arrow",
    "minecraft:block_display",
    "minecraft:tnt_minecart",
    "minecraft:cave_spider",
    "minecraft:villager",
    "minecraft:wolf",
    "minecraft:birch_boat",
    "minecraft:spruce_boat",
    "minecraft:ocelot",
    "minecraft:vex",
    "minecraft:birch_chest_boat",
    "minecraft:cushion",
    "minecraft:pig",
    "minecraft:zombified_piglin",
    "minecraft:breeze_wind_charge",
    "minecraft:drowned",
    "minecraft:zombie",
    "minecraft:ghast",
    "minecraft:wind_charge",
    "minecraft:parched",
    "minecraft:copper_golem",
    "minecraft:pale_oak_boat",
    "minecraft:trader_llama",
    "minecraft:axolotl",
    "minecraft:evoker_fangs",
    "minecraft:bogged",
    "minecraft:mooshroom",
    "minecraft:ravager",
    "minecraft:mangrove_chest_boat",
    "minecraft:leash_knot",
    "minecraft:horse",
    "minecraft:spawner_minecart",
    "minecraft:evoker",
    "minecraft:marker",
    "minecraft:sulfur_cube",
    "minecraft:minecart",
    "minecraft:chest_minecart",
    "minecraft:oak_boat",
    "minecraft:warden",
    "minecraft:vindicator",
    "minecraft:glow_squid",
    "minecraft:enderman",
    "minecraft:lightning_bolt",
    "minecraft:squid",
];

pub(crate) const REGISTRY: &str = "minecraft:entity_type";

/// A captured registry entry already has a key and an object. Refuse
/// overwrites and aliases before either registration path can bind them.
pub(crate) fn registration_conflict(id: &str, value: &crate::runtime::Value) -> bool {
    ENTITY_TYPES.contains(&id)
        || matches!(value, crate::runtime::Value::Host(h) if h.kind() == crate::runtime::HostKind::GameRegistryObject
            && h.key().starts_with("game/entity_type/"))
}

pub(crate) fn handle(id: &str) -> Option<crate::runtime::Value> {
    crate::runtime::HostRef::vanilla_entity_type(id).map(crate::runtime::Value::Host)
}

/// Verified with javap -c -p on both 26.3 initializers. Each EntityTypeIds
/// field calls create with the lowercase path. EntityTypes stores register's
/// result for that same key in its namesake field (161 of 161).
fn field_id(name: &str) -> Option<&'static str> {
    if !name
        .bytes()
        .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
    {
        return None;
    }
    ENTITY_TYPES.iter().copied().find(|id| {
        id.strip_prefix("minecraft:")
            .is_some_and(|path| path.eq_ignore_ascii_case(name))
    })
}

pub(crate) fn static_field(r: &crate::runtime::MethodRef) -> Option<crate::runtime::Value> {
    if r.owner != "net/minecraft/world/entity/EntityTypes"
        || r.descriptor != "Lnet/minecraft/world/entity/EntityType;"
    {
        return None;
    }
    handle(field_id(&r.name)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::{
        Host, HostKind, HostRef, MethodRef, NativeError, StdHost, Value, host_ids, host_optional,
        host_registry,
    };

    const OWNER: &str = "net/minecraft/world/entity/EntityTypes";
    const DESC: &str = "Lnet/minecraft/world/entity/EntityType;";
    fn member(owner: &str, name: &str, descriptor: &str) -> MethodRef {
        MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        }
    }

    #[test]
    fn vanilla_entity_type_fields_match_captured_registry_entries() {
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        let registry = host_registry::registry("minecraft:entity_type");
        let read = member(
            "net/minecraft/core/DefaultedMappedRegistry",
            "getOptional",
            "(Lnet/minecraft/resources/Identifier;)Ljava/util/Optional;",
        );
        let mut unique = std::collections::HashSet::new();
        for &id in ENTITY_TYPES {
            let name = id.strip_prefix("minecraft:").unwrap().to_ascii_uppercase();
            let result = host.get_static(&member(OWNER, &name, DESC));
            assert!(
                matches!(&result, Ok(Value::Host(field)) if field.key() == format!("game/entity_type/{id}")),
                "wrong field for {name}: {result:?}"
            );
            let Ok(Value::Host(field)) = result else {
                unreachable!()
            };
            assert!(field.is_vanilla_entity_type() && field.canonical());
            assert_eq!(field.class(), None);
            assert_eq!(
                field.declared_types(),
                &["net/minecraft/world/entity/EntityType"]
            );
            assert!(unique.insert(field.key().to_owned()));
            let result = host
                .invoke_instance(&read, &registry, &[host_ids::identifier_of_text(id)])
                .unwrap();
            let Some(Value::Host(lookup)) = host_optional::optional_present(&result) else {
                panic!("missing {id}");
            };
            assert!(lookup.is_vanilla_entity_type());
            assert_eq!(field.same_object(&lookup), Some(true));
        }
        assert_eq!(unique.len(), 161);
        assert_eq!(host.unknown_host_call_count(), 0);
    }

    #[test]
    fn vanilla_entity_type_registrations_preserve_the_bijection() {
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        let registry = host_registry::registry(REGISTRY);
        let reg = "net/minecraft/core/Registry";
        let frog = host.get_static(&member(OWNER, "FROG", DESC)).unwrap();
        let tadpole = host.get_static(&member(OWNER, "TADPOLE", DESC)).unwrap();
        let supplied = Value::Host(HostRef::new(
            HostKind::JarObject,
            "net/minecraft/world/entity/EntityType#31",
        ));
        let mut counted = 0;
        for (id, value) in [
            ("minecraft:frog", &supplied),
            ("minecraft:frog", &tadpole),
            ("demo:alias", &frog),
        ] {
            let identifier = host_ids::identifier_of_text(id);
            let key = host_ids::resource_key_named(REGISTRY, id);
            let text = Value::Ref(Some(id.strip_prefix("minecraft:").unwrap_or(id).to_owned()));
            for (method, descriptor, argument) in [
                (
                    "register",
                    "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/Identifier;Ljava/lang/Object;)Ljava/lang/Object;",
                    &identifier,
                ),
                (
                    "register",
                    "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/ResourceKey;Ljava/lang/Object;)Ljava/lang/Object;",
                    &key,
                ),
                (
                    "register",
                    "(Lnet/minecraft/core/Registry;Ljava/lang/String;Ljava/lang/Object;)Ljava/lang/Object;",
                    &text,
                ),
                (
                    "registerForHolder",
                    "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/Identifier;Ljava/lang/Object;)Lnet/minecraft/core/Holder$Reference;",
                    &identifier,
                ),
                (
                    "registerForHolder",
                    "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/ResourceKey;Ljava/lang/Object;)Lnet/minecraft/core/Holder$Reference;",
                    &key,
                ),
            ] {
                let call = member(reg, method, descriptor);
                assert!(
                    matches!(host.invoke(&call, &[registry.clone(), argument.clone(), value.clone()]),
                    Err(NativeError::UnknownHostCall(ref observed)) if *observed == call)
                );
                counted += 1;
                assert_eq!(host.unknown_host_call_count(), counted);
                assert!(host.registrations().is_empty());
            }
            let call = member(
                "net/minecraft/core/MappedRegistry",
                "register",
                "(Lnet/minecraft/resources/ResourceKey;Ljava/lang/Object;Lnet/minecraft/core/RegistrationInfo;)Lnet/minecraft/core/Holder$Reference;",
            );
            assert!(
                matches!(host.invoke_instance(&call, &registry, &[key, value.clone(),
                Value::Ref(Some("registration/experimental".into()))]),
                Err(NativeError::UnknownHostCall(ref observed)) if *observed == call)
            );
            counted += 1;
            assert_eq!(host.unknown_host_call_count(), counted);
            assert!(host.registrations().is_empty());
        }
        let forward = member(
            reg,
            "getValue",
            "(Lnet/minecraft/resources/Identifier;)Ljava/lang/Object;",
        );
        let reverse = member(
            reg,
            "getKey",
            "(Ljava/lang/Object;)Lnet/minecraft/resources/Identifier;",
        );
        let id = host_ids::identifier_of_text("minecraft:frog");
        assert_eq!(
            host.invoke_instance(&forward, &registry, std::slice::from_ref(&id))
                .unwrap(),
            frog
        );
        assert_eq!(
            host.invoke_instance(&reverse, &registry, std::slice::from_ref(&frog))
                .unwrap(),
            id
        );
        assert_eq!(host.unknown_host_call_count(), 18);
    }

    #[test]
    fn vanilla_entity_type_fields_reject_unproven_reads() {
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        for invalid in [
            member(OWNER, "frog", DESC),
            member(OWNER, "FROG", "Ljava/lang/Object;"),
            member(OWNER, "FROG_VARIANT", DESC),
            member("net/minecraft/world/entity/EntityTypeIds", "FROG", DESC),
        ] {
            assert!(matches!(
                host.get_static(&invalid),
                Err(NativeError::UnknownHostCall(_))
            ));
        }
        let registry = host_registry::registry("minecraft:entity_type");
        let forged = HostRef::new(
            HostKind::GameRegistryObject,
            "game/entity_type/minecraft:frog",
        );
        assert!(!forged.is_vanilla_entity_type());
        assert!(forged.declared_types().is_empty());
        let real = HostRef::vanilla_entity_type("minecraft:frog").unwrap();
        let decoded = HostRef::decode(&real.encode()).unwrap();
        let ty = "net/minecraft/world/entity/EntityType";
        let hierarchy = crate::runtime::host_ref::JdkHierarchy;
        assert_eq!(real.instance_of(ty, &hierarchy), Some(true));
        for unproven in [&forged, &decoded] {
            assert!(!unproven.canonical());
            assert_eq!(unproven.instance_of(ty, &hierarchy), None);
            assert_eq!(real.same_object(unproven), None);
            assert_eq!(unproven.same_object(&real), None);
        }
        let read = member(
            "net/minecraft/core/Registry",
            "getKey",
            "(Ljava/lang/Object;)Lnet/minecraft/resources/Identifier;",
        );
        assert!(matches!(
            host.invoke_instance(&read, &registry, &[Value::Host(forged)]),
            Err(NativeError::UnknownHostCall(_))
        ));
        assert_eq!(host.unknown_host_call_count(), 5);
    }
}

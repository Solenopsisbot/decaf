use crate::runtime::{HostKind, HostRef, MethodRef, NativeError, StdHost, Value};

const OWNER: &str = "net/minecraft/world/level/block/entity/BlockEntityTypes";
const DESC: &str = "Lnet/minecraft/world/level/block/entity/BlockEntityType;";
pub(crate) const PREFIX: &str = "client/block-entity-type/";

// Each 26.3 field is static final and already registered. Give the bridge a
// distinct static root per field, independent of the handle's allocation.
macro_rules! fields {
    ($(($name:literal, $path:literal)),* $(,)?) => {
        &[$(($name, concat!("minecraft:", $path), concat!("BlockEntityTypes.", $name))),*]
    };
}

const FIELDS: &[(&str, &str, &str)] = fields![
    ("FURNACE", "furnace"),
    ("CHEST", "chest"),
    ("TRAPPED_CHEST", "trapped_chest"),
    ("ENDER_CHEST", "ender_chest"),
    ("JUKEBOX", "jukebox"),
    ("DISPENSER", "dispenser"),
    ("DROPPER", "dropper"),
    ("SIGN", "sign"),
    ("HANGING_SIGN", "hanging_sign"),
    ("MOB_SPAWNER", "mob_spawner"),
    ("CREAKING_HEART", "creaking_heart"),
    ("PISTON", "piston"),
    ("BREWING_STAND", "brewing_stand"),
    ("ENCHANTING_TABLE", "enchanting_table"),
    ("END_PORTAL", "end_portal"),
    ("BEACON", "beacon"),
    ("SKULL", "skull"),
    ("DAYLIGHT_DETECTOR", "daylight_detector"),
    ("HOPPER", "hopper"),
    ("COMPARATOR", "comparator"),
    ("BANNER", "banner"),
    ("STRUCTURE_BLOCK", "structure_block"),
    ("END_GATEWAY", "end_gateway"),
    ("COMMAND_BLOCK", "command_block"),
    ("SHULKER_BOX", "shulker_box"),
    ("CONDUIT", "conduit"),
    ("BARREL", "barrel"),
    ("SMOKER", "smoker"),
    ("BLAST_FURNACE", "blast_furnace"),
    ("LECTERN", "lectern"),
    ("BELL", "bell"),
    ("JIGSAW", "jigsaw"),
    ("CAMPFIRE", "campfire"),
    ("BEEHIVE", "beehive"),
    ("SCULK_SENSOR", "sculk_sensor"),
    ("CALIBRATED_SCULK_SENSOR", "calibrated_sculk_sensor"),
    ("SCULK_CATALYST", "sculk_catalyst"),
    ("SCULK_SHRIEKER", "sculk_shrieker"),
    ("CHISELED_BOOKSHELF", "chiseled_bookshelf"),
    ("SHELF", "shelf"),
    ("BRUSHABLE_BLOCK", "brushable_block"),
    ("DECORATED_POT", "decorated_pot"),
    ("CRAFTER", "crafter"),
    ("TRIAL_SPAWNER", "trial_spawner"),
    ("VAULT", "vault"),
    ("TEST_BLOCK", "test_block"),
    ("TEST_INSTANCE_BLOCK", "test_instance_block"),
    ("COPPER_GOLEM_STATUE", "copper_golem_statue"),
    ("POTENT_SULFUR", "potent_sulfur"),
];

pub(crate) fn static_field(
    host: &mut StdHost,
    r: &MethodRef,
) -> Option<Result<Value, NativeError>> {
    if r.owner != OWNER || r.descriptor != DESC {
        return None;
    }
    let &(_, id, root) = FIELDS.iter().find(|(name, _, _)| *name == r.name)?;
    // A pinned object can outlive the selection that proved the field held it.
    // Recheck before giving the bridge its root, even on a repeated read.
    if !host.game_static_exact(OWNER, &r.name, DESC) {
        return Some(host.unknown_host_call(r));
    }
    let handle = HostRef::new(HostKind::GameRegistryObject, format!("{PREFIX}{id}"))
        .with_static_root(root)?;
    Some(Ok(Value::Host(handle)))
}

pub(crate) fn is_vanilla_id(id: &str) -> bool {
    FIELDS.iter().any(|&(_, location, _)| location == id)
}

/// A key reconstructed from text lacks the field producer's provenance.
pub(crate) fn vanilla_id(handle: &HostRef) -> Option<&str> {
    if handle.kind() != HostKind::GameRegistryObject {
        return None;
    }
    let root = handle.static_root()?;
    let id = handle.key().strip_prefix(PREFIX)?;
    FIELDS
        .iter()
        .any(|&(_, location, field)| field == root && location == id)
        .then_some(id)
}

impl StdHost {
    /// The id of the `BlockEntityTypes` singleton `value` is, when it still carries the root its
    /// field read gave it. Marker text alone proves nothing.
    pub fn vanilla_block_entity_type(value: &Value) -> Option<&str> {
        match value {
            Value::Host(handle) if handle.canonical() => vanilla_id(handle),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::{GameMixins, Host, Selection, host_registry};

    const REGISTRY: &str = "minecraft:block_entity_type";

    fn field(name: &str) -> MethodRef {
        MethodRef {
            owner: OWNER.into(),
            name: name.into(),
            descriptor: DESC.into(),
        }
    }

    #[test]
    fn block_entity_field_reads_require_the_current_selection() {
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        let chest = field("CHEST");
        let Value::Host(original) = host.get_static(&chest).unwrap() else {
            panic!()
        };
        // An unreadable Mixin cannot prove that the field still holds the vanilla object.
        let edits = [("demo/Swap".into(), [OWNER.into()].into())].into();
        let changed = Selection::build(&edits, vec![], &|_| None);
        for selection in [GameMixins::Pending, GameMixins::Selected(changed.into())] {
            host.install_game_mixins(selection);
            for name in ["CHEST", "CHEST", "FURNACE"] {
                assert!(!host.game_static_exact(OWNER, name, DESC));
                let read = field(name);
                let before = host.counted_unknown_method_calls(&read);
                assert!(matches!(
                    host.get_static(&read),
                    Err(NativeError::UnknownHostCall(member)) if member == read
                ));
                assert_eq!(host.counted_unknown_method_calls(&read), before + 1);
            }
        }
        host.install_game_mixins(GameMixins::Selected(
            Selection::default().with_empty_field_stores().into(),
        ));
        for _ in 0..2 {
            let Value::Host(restored) = host.get_static(&chest).unwrap() else {
                panic!()
            };
            assert_eq!(original.same_object(&restored), Some(true));
        }
        assert_eq!(host.unknown_host_call_count(), 6);
    }

    #[test]
    fn block_entity_fields_already_occupy_their_ids_and_values() {
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        let fresh =
            crate::runtime::jar_object::handle(format!("{}#1", crate::runtime::entity_builder::EXTENDED_BE_TYPE));
        let mut roots = std::collections::HashSet::new();
        let mut ids = std::collections::HashSet::new();
        for &(name, id, _) in FIELDS {
            let read = field(name);
            let Value::Host(first) = host.get_static(&read).unwrap() else {
                panic!("{name}")
            };
            let again = host.get_static(&read).unwrap();
            let Value::Host(second) = &again else {
                panic!("{name}")
            };
            assert!(roots.insert(first.static_root().unwrap()));
            assert!(ids.insert(id));
            assert_eq!(first.same_object(second), Some(true));
            assert_eq!(vanilla_id(second), Some(id));
            assert!(host.block_entity_conflict(REGISTRY, id, &fresh));
            assert!(host.block_entity_conflict(REGISTRY, "demo:alias", &again));
            assert!(!host.block_entity_conflict("demo:other", id, &again));
        }
        assert_eq!(roots.len(), 49);
        for id in ["demo:chest", "minecraft:chest_extra", "minecraft:unknown"] {
            assert!(!host.block_entity_conflict(REGISTRY, id, &fresh));
        }
        assert!(host.registrations().is_empty());
        assert_eq!(host.unknown_host_call_count(), 0);
    }

    #[test]
    fn block_entity_marker_text_does_not_prove_a_vanilla_singleton() {
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        let Value::Host(real) = host.get_static(&field("CHEST")).unwrap() else {
            panic!()
        };
        let decoded = HostRef::decode(&real.encode()).unwrap();
        let copy = HostRef::new(HostKind::GameRegistryObject, real.key());
        assert!(real.canonical());
        assert!(!decoded.canonical());
        assert_eq!(decoded.same_object(&copy), None);
        assert_eq!(real.same_object(&decoded), None);
        assert_eq!(copy.same_object(&real), None);
        assert_eq!(
            StdHost::vanilla_block_entity_type(&Value::Host(real.clone())),
            Some("minecraft:chest")
        );
        let forged = HostRef::new(HostKind::GameRegistryObject, real.key());
        for value in [forged, HostRef::decode(&real.encode()).unwrap()] {
            assert_eq!(
                StdHost::vanilla_block_entity_type(&Value::Host(value)),
                None
            );
        }
        let get_key = MethodRef {
            owner: "net/minecraft/core/Registry".into(),
            name: "getKey".into(),
            descriptor: "(Ljava/lang/Object;)Lnet/minecraft/resources/Identifier;".into(),
        };
        let registry = host_registry::registry(REGISTRY);
        for value in [
            Value::Host(decoded),
            Value::Host(copy),
            Value::Host(HostRef::new(HostKind::JarObject, real.key())),
            Value::Ref(Some(real.key().to_owned())),
            Value::Host(HostRef::new(
                HostKind::GameRegistryObject,
                format!("{PREFIX}demo:chest"),
            )),
        ] {
            assert!(!host.block_entity_conflict(REGISTRY, "demo:alias", &value));
            assert!(matches!(
                host.invoke_instance(&get_key, &registry, &[value]),
                Err(NativeError::UnknownHostCall(_))
            ));
        }
    }
}

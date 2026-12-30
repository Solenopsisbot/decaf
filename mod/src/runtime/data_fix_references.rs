//! `net.minecraft.util.datafix.fixes.References`: the 53 `DSL.TypeReference` constants of 26.3.
//!
//! Each is `References.reference(id)`, an object of the class's one anonymous class. It holds only
//! its id: `typeName()` answers it and `toString()` answers it after an `@`. `equals` and
//! `hashCode` are `Object`'s. [`TYPES`] was read from the real server class on Java 25 (public
//! fields in order, with `typeName()`); the class is initialized by the game's bootstrap, before
//! any mod.
//!
//! What a data fixer does with a reference isn't modelled: a call that takes one is answered or
//! counted by its own rule. A mod's own `reference(String)` stays counted.

use crate::runtime::host_ref::{ClassHierarchy, HostKind, HostRef, Methods, Nested};
use crate::runtime::{Host, MethodRef, NativeError, StdHost, Value};

const REFERENCES: &str = "net/minecraft/util/datafix/fixes/References";
pub(crate) const REFERENCE: &str = "net/minecraft/util/datafix/fixes/References$1";
const TYPE_REFERENCE: &str = "com/mojang/datafixers/DSL$TypeReference";

/// Field name and type name, in declaration order.
const TYPES: &[(&str, &str)] = &[
    ("LEVEL", "level"),
    ("LIGHTWEIGHT_LEVEL", "lightweight_level"),
    ("PLAYER", "player"),
    ("CHUNK", "chunk"),
    ("HOTBAR", "hotbar"),
    ("OPTIONS", "options"),
    ("STRUCTURE", "structure"),
    ("STATS", "stats"),
    ("SAVED_DATA_COMMAND_STORAGE", "saved_data/command_storage"),
    (
        "SAVED_DATA_CUSTOM_BOSS_EVENTS",
        "saved_data/custom_boss_events",
    ),
    (
        "SAVED_DATA_ENDER_DRAGON_FIGHT",
        "saved_data/ender_dragon_fight",
    ),
    ("SAVED_DATA_GAME_RULES", "saved_data/game_rules"),
    ("SAVED_DATA_TICKETS", "saved_data/tickets"),
    ("SAVED_DATA_MAP_DATA", "saved_data/map_data"),
    ("SAVED_DATA_MAP_INDEX", "saved_data/idcounts"),
    ("SAVED_DATA_RAIDS", "saved_data/raids"),
    ("SAVED_DATA_RANDOM_SEQUENCES", "saved_data/random_sequences"),
    ("SAVED_DATA_SCHEDULED_EVENTS", "saved_data/scheduled_events"),
    ("SAVED_DATA_SCOREBOARD", "saved_data/scoreboard"),
    ("SAVED_DATA_STOPWATCHES", "saved_data/stopwatches"),
    (
        "SAVED_DATA_STRUCTURE_FEATURE_INDICES",
        "saved_data/structure_feature_indices",
    ),
    ("SAVED_DATA_WANDERING_TRADER", "saved_data/wandering_trader"),
    ("SAVED_DATA_WEATHER", "saved_data/weather"),
    ("SAVED_DATA_WORLD_BORDER", "saved_data/world_border"),
    ("SAVED_DATA_WORLD_CLOCKS", "saved_data/world_clocks"),
    (
        "SAVED_DATA_WORLD_GEN_SETTINGS",
        "saved_data/world_gen_settings",
    ),
    ("ADVANCEMENTS", "advancements"),
    ("POI_CHUNK", "poi_chunk"),
    ("ENTITY_CHUNK", "entity_chunk"),
    ("DEBUG_PROFILE", "debug_profile"),
    ("BLOCK_ENTITY", "block_entity"),
    ("ITEM_STACK", "item_stack"),
    ("BLOCK_STATE", "block_state"),
    ("FLAT_BLOCK_STATE", "flat_block_state"),
    ("DATA_COMPONENTS", "data_components"),
    ("VILLAGER_TRADE", "villager_trade"),
    ("PARTICLE", "particle"),
    ("TEXT_COMPONENT", "text_component"),
    ("ENTITY_EQUIPMENT", "entity_equipment"),
    ("ENTITY_NAME", "entity_name"),
    ("ENTITY_TREE", "entity_tree"),
    ("ENTITY", "entity"),
    ("BLOCK_NAME", "block_name"),
    ("ITEM_NAME", "item_name"),
    ("GAME_EVENT_NAME", "game_event_name"),
    ("UNTAGGED_SPAWNER", "untagged_spawner"),
    ("STRUCTURE_FEATURE", "structure_feature"),
    ("OBJECTIVE", "objective"),
    ("TEAM", "team"),
    ("RECIPE", "recipe"),
    ("BIOME", "biome"),
    (
        "MULTI_NOISE_BIOME_SOURCE_PARAMETER_LIST",
        "multi_noise_biome_source_parameter_list",
    ),
    ("WORLD_GEN_SETTINGS", "world_gen_settings"),
];

fn type_name(handle: &HostRef) -> Option<&'static str> {
    if handle.kind() != HostKind::DataFixReference {
        return None;
    }
    TYPES
        .iter()
        .find(|(field, _)| *field == handle.key())
        .map(|(_, name)| *name)
}

impl StdHost {
    /// The constant a `getstatic` of `References` reads, or `None` to count it: another field, a
    /// class of a jar's own, NeoForge's patched game, or a Mixin that may have changed either class.
    pub(crate) fn data_fix_reference(&self, r: &MethodRef) -> Option<Value> {
        if r.owner != REFERENCES || r.descriptor != "Lcom/mojang/datafixers/DSL$TypeReference;" {
            return None;
        }
        let (field, _) = TYPES.iter().find(|(field, _)| *field == r.name)?;
        (!self.is_neoforge_game_classes()
            && self.references_unedited()
            && self.game_static_exact(&r.owner, &r.name, &r.descriptor))
        .then(|| Value::Host(HostRef::new(HostKind::DataFixReference, *field)))
    }

    fn references_unedited(&self) -> bool {
        [REFERENCES, REFERENCE].iter().all(|class| {
            !self.linked_classes.contains_key(class) && !self.entity_owner_hooked(class)
        })
    }

    /// `typeName()` and `toString()` on one of the constants.
    pub(crate) fn data_fix_reference_call(&self, r: &MethodRef, receiver: &Value) -> Option<Value> {
        let Value::Host(handle) = receiver else {
            return None;
        };
        let name = type_name(handle)?;
        if !self.references_unedited() {
            return None;
        }
        let text = match (r.name.as_str(), r.descriptor.as_str()) {
            ("typeName", "()Ljava/lang/String;") => name.to_owned(),
            ("toString", "()Ljava/lang/String;") => format!("@{name}"),
            _ => return None,
        };
        Some(Value::Ref(Some(text)))
    }
}

fn to_string(handle: &HostRef, _: &mut dyn Nested) -> Result<Option<String>, NativeError> {
    Ok(type_name(handle).map(|name| format!("@{name}")))
}

fn hash_code(_: &HostRef, _: &mut dyn Nested) -> Result<Option<i32>, NativeError> {
    Ok(None)
}

fn equals(
    handle: &HostRef,
    other: &Value,
    _: &mut dyn Nested,
) -> Result<Option<bool>, NativeError> {
    Ok(match other {
        Value::Host(other) => handle.same_object(other),
        _ => Some(false),
    })
}

fn instance_of(_: &HostRef, wanted: &str, hierarchy: &dyn ClassHierarchy) -> Option<bool> {
    if matches!(wanted, REFERENCE | TYPE_REFERENCE | "java/lang/Object") {
        return Some(true);
    }
    (wanted.starts_with('[')
        || hierarchy.is_interface(wanted) == Some(false)
        || crate::runtime::host_ref::exact_class_rules_out(REFERENCE, wanted))
    .then_some(false)
}

/// One object per field, held by its class.
pub(crate) const METHODS: Methods = Methods {
    to_string,
    hash_code,
    equals,
    instance_of,
    crosses_jars: |_, _| true,
    compare_to: None,
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::game_mixin_gate::{GameMixins, Selection};
    use std::sync::Arc;

    fn field(name: &str) -> MethodRef {
        MethodRef {
            owner: REFERENCES.into(),
            name: name.into(),
            descriptor: "Lcom/mojang/datafixers/DSL$TypeReference;".into(),
        }
    }

    fn seeded(rows: &[String]) -> StdHost {
        let mut host = StdHost::new().with_game_version("26.3");
        host.set_launch_mixin_decisions(crate::runtime::LaunchMixinDecisions::parse(rows).unwrap());
        host.install_game_mixins(GameMixins::Selected(Arc::new(
            Selection::default().with_empty_field_stores(),
        )));
        host
    }

    #[test]
    fn each_constant_names_its_type_and_is_itself() {
        let host = seeded(&[]);
        let text = |value: &Value, owner: &str, name: &str| {
            let call = MethodRef {
                owner: owner.into(),
                name: name.into(),
                descriptor: "()Ljava/lang/String;".into(),
            };
            host.data_fix_reference_call(&call, value)
        };
        let mut seen = Vec::new();
        for (name, id) in TYPES {
            let value = host.data_fix_reference(&field(name)).unwrap();
            for owner in [REFERENCE, TYPE_REFERENCE] {
                assert_eq!(
                    text(&value, owner, "typeName"),
                    Some(Value::Ref(Some((*id).into())))
                );
            }
            assert_eq!(
                text(&value, REFERENCE, "toString"),
                Some(Value::Ref(Some(format!("@{id}"))))
            );
            assert_eq!(text(&value, REFERENCE, "getClass"), None);
            assert_eq!(host.data_fix_reference(&field(name)), Some(value.clone()));
            assert!(!seen.contains(&value), "{name}");
            seen.push(value);
        }
        assert_eq!(seen.len(), 53);
    }

    #[test]
    fn anything_else_and_any_mixin_on_either_class_counts() {
        let host = seeded(&[]);
        assert_eq!(host.data_fix_reference(&field("SAVED_DATA")), None);
        let mut other = field("LEVEL");
        other.owner = "net/minecraft/util/datafix/fixes/Other".into();
        assert_eq!(host.data_fix_reference(&other), None);
        let level = host.data_fix_reference(&field("LEVEL")).unwrap();
        let name = MethodRef {
            owner: REFERENCE.into(),
            name: "typeName".into(),
            descriptor: "()Ljava/lang/String;".into(),
        };
        for class in [REFERENCES, REFERENCE] {
            let host = seeded(&[format!("?\t{class}")]);
            assert_eq!(host.data_fix_reference(&field("LEVEL")), None, "{class}");
            assert_eq!(host.data_fix_reference_call(&name, &level), None, "{class}");
        }
        let host = seeded(&["*\tglobal".into()]);
        assert_eq!(host.data_fix_reference(&field("LEVEL")), None);
    }
}

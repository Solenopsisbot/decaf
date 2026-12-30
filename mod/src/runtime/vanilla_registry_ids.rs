//! Whether a registration would meet an entry vanilla made.
//!
//! `MappedRegistry.register` throws an `IllegalStateException` for an occupied key and for an
//! object that is registered already, before it records anything (26.3). The host sees only the
//! registrations of mods, so vanilla's own come from this table: the ids of every built-in registry,
//! from the 26.3 server's own data report (`--reports`, `registries.json`). Each line is a registry and
//! its entries, without the namespace `minecraft`.
use crate::runtime::{HostKind, Value, host_ids, jar_object, sound_event, unknown_value_call};

const IDS: &str = crate::runtime::vendored_vanilla_registry_ids_26_3_tsv::VENDORED_DATA;
const VANILLA: &str = "minecraft:";

/// The entries of vanilla's built-in `registry`; `None` when the report lists no such one.
fn entries(registry: &str) -> Option<&'static str> {
    let registry = registry.strip_prefix(VANILLA)?;
    IDS.lines()
        .find_map(|line| line.strip_prefix(registry)?.strip_prefix('\t'))
}

/// Whether vanilla registers `id` in `registry`, or may: both are in vanilla's namespace and the report
/// has no such registry.
fn occupied(registry: &str, id: &str) -> bool {
    match entries(registry) {
        // Brigadier's argument types keep their namespace in the table.
        Some(paths) => {
            let path = id.strip_prefix(VANILLA).unwrap_or(id);
            paths.split(' ').any(|entry| entry == path)
        }
        None => registry.starts_with(VANILLA) && id.starts_with(VANILLA),
    }
}

/// Whether `value` is, or may be, the object vanilla registered as some entry of `registry`: a handle
/// that spells the entry, a vanilla static field, or the unknown result of a counted call or read. A
/// `new` of the mod, a sound event it made and its lambda are objects of its own.
fn vanillas_own(registry: &str, value: &Value) -> bool {
    // Nothing of vanilla's is in a registry a mod built, whatever its name is.
    if entries(registry).is_none() {
        return false;
    }
    if unknown_value_call(value).is_some() {
        return true;
    }
    let Value::Host(handle) = value else {
        return false;
    };
    if let Some(key) = jar_object::object_key(value) {
        let serial = key.rsplit_once('#').map_or("", |(_, serial)| serial);
        return serial.is_empty() || !serial.bytes().all(|b| b.is_ascii_digit());
    }
    if handle.kind() == HostKind::Callback {
        return false;
    }
    if sound_event::parse(handle.key()).is_some() {
        return sound_event::direct_id(value).is_some();
    }
    if let Some(id) = host_ids::identifier_key(value) {
        return occupied(registry, id);
    }
    handle
        .key()
        .split(|c: char| !(c.is_ascii_alphanumeric() || "_.-:/".contains(c)))
        .any(|word| {
            word.find(VANILLA)
                .is_some_and(|at| occupied(registry, &word[at..]))
        })
}

/// Whether registering `value` as `id` in `registry` meets an entry of vanilla's, or may: the real
/// call then throws and records nothing, so the caller counts it and makes no row.
pub(crate) fn conflict(registry: &str, id: &str, value: &Value) -> bool {
    occupied(registry, id) || vanillas_own(registry, value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::{Host, HostRef, MethodRef, NativeError, StdHost, host_registry};

    fn vanilla(key: &str) -> Value {
        crate::runtime::game_object::server_value(key.to_owned())
    }

    /// Both registering calls of a key vanilla has, and of an object vanilla registered, are
    /// refused and leave no row; the same calls with a key and an object of the mod's own do not.
    #[test]
    fn a_registration_over_an_entry_of_vanillas_is_refused_and_makes_no_row() {
        let own = |class: &str, serial: u32| {
            Value::Host(HostRef::new(
                HostKind::JarObject,
                format!("net/minecraft/{class}#{serial}"),
            ))
        };
        const PARTICLE: &str = "core/particles/SimpleParticleType";
        for (registry, id, value, refused) in [
            ("item", "minecraft:stone", own("world/item/Item", 1), true),
            (
                "item",
                "demo:stone",
                vanilla("game/item/minecraft:stone"),
                true,
            ),
            ("item", "demo:stone", own("world/item/Item", 1), false),
            (
                "block",
                "minecraft:stone",
                own("world/level/block/Block", 2),
                true,
            ),
            (
                "block",
                "demo:stone",
                vanilla("game/block/minecraft:stone"),
                true,
            ),
            ("particle_type", "minecraft:flame", own(PARTICLE, 3), true),
            ("particle_type", "demo:flame", own(PARTICLE, 3), false),
            // A free name in vanilla's own namespace is free.
            (
                "particle_type",
                "minecraft:demo_flame",
                own(PARTICLE, 3),
                false,
            ),
            (
                "sound_event",
                "minecraft:ambient.cave",
                own("sounds/SoundEvent", 4),
                true,
            ),
        ] {
            let registry = format!("minecraft:{registry}");
            for (name, result) in [
                ("register", "Ljava/lang/Object;"),
                ("registerForHolder", "Lnet/minecraft/core/Holder$Reference;"),
            ] {
                let mut host = StdHost::new().with_strict_unknown_host_calls();
                let call = MethodRef {
                    owner: "net/minecraft/core/Registry".into(),
                    name: name.into(),
                    descriptor: format!(
                        "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/Identifier;Ljava/lang/Object;){result}"
                    ),
                };
                let answer = host.invoke(
                    &call,
                    &[
                        host_registry::registry(&registry),
                        host_ids::identifier_of_text(id),
                        value.clone(),
                    ],
                );
                let what = format!("{name} {registry} {id} {value:?}: {answer:?}");
                if refused {
                    assert!(
                        matches!(&answer, Err(NativeError::UnknownHostCall(asked)) if *asked == call),
                        "{what}"
                    );
                    assert!(host.registrations().is_empty(), "{what}");
                } else {
                    assert!(answer.is_ok(), "{what}");
                    assert_eq!(host.registrations().len(), 1, "{what}");
                }
            }
        }
    }

    /// Nothing of vanilla's is in a registry of a mod.
    #[test]
    fn a_mods_own_registry_takes_any_name() {
        let stone = vanilla("game/block/minecraft:stone");
        assert!(conflict("minecraft:block", "demo:a", &stone));
        assert!(!conflict("demo:machines", "minecraft:stone", &stone));
        // A name in vanilla's namespace that is no built-in registry's: its entries are unknown.
        assert!(conflict("minecraft:biome", "minecraft:plains", &stone));
    }
}

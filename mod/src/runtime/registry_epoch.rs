//! The registry epoch: when the host may answer that a built-in registry
//! *lacks* an id.
//!
//! The host holds none of vanilla's registry objects, only captured id
//! tables, and it sees a registration only when a jar's call reaches it. So a
//! miss in a vanilla registry is normally counted (#696, #721): another
//! registration the host never saw may hold the id. 26.3's
//! `DefaultedMappedRegistry#getOptional(Identifier)` is
//! `Optional.ofNullable(MappedRegistry.getValue(id))` over the `byLocation`
//! `HashMap`, and `MappedRegistry#get(Identifier)` and `containsKey` read
//! the same map. So absence is exact once the map's whole key set is known.
//!
//! The key set is known only while all of these hold, and the epoch closes
//! for the rest of the run the moment any one fails:
//!
//! * The registry's vanilla contents are a complete capture. Only
//!   `minecraft:block` (`vanilla_blocks.rs`, every `Blocks` field) and
//!   `minecraft:item` (`vanilla_items.rs`) qualify.
//! * The run is a real Fabric selection on the pinned surface. The HotSpot
//!   bridge opens the epoch ([`StdHost::open_registry_epoch`]) with its
//!   registry window, and the window closes on any bridge refusal, off-thread
//!   dispatch or second identity (`SessionLedger::close_registry_window`).
//!   The interpreter never opens it.
//! * No call has been counted since the run began. Any counted call may have
//!   had registration effects the host did not see: a counted
//!   `Registry.register`, a Fabric API counted shim, a counted builder's
//!   `build`, or a game method that would have run a jar callback. This is
//!   deliberately coarse. Proving a counted member free of registration
//!   effects would take a whole-program call graph, and a list of exempt
//!   members would be exemption by name.
//! * No `RegistryEntryAddedCallback` event or alias table has escaped
//!   ([`StdHost::expose_registry_hooks`]) for any registry. A listener on one
//!   registry can register into another, and the host does not run listeners.
//! * No selected Mixin targets the registry classes, `BuiltInRegistries`,
//!   `Bootstrap` or the registry's content class (`Blocks`, `Items`). Such a
//!   Mixin can change what bootstrap registered or how lookups read the map.
//!   The check reads the pack's selected targets
//!   ([`StdHost::pack_mixin_configs`]), so it gates nothing until that map is
//!   filled on a path.
//! * The run is not on NeoForge's game classes.
//!
//! Presence never needs the epoch. An observed row or a captured vanilla
//! entry is in the registry whatever else ran, because 26.3 registries never
//! remove entries during mod initialization.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::runtime::{Host, StdHost};

/// The registries whose complete vanilla key set the host captured.
const COMPLETE: &[(&str, &str)] = &[
    ("minecraft:block", "net/minecraft/world/level/block/Blocks"),
    ("minecraft:item", "net/minecraft/world/item/Items"),
];

/// Classes a selected Mixin must not target while the epoch answers absence
/// in any registry. 26.3's registry implementation and its bootstrap.
const REGISTRY_CLASSES: &[&str] = &[
    "net/minecraft/core/Registry",
    "net/minecraft/core/WritableRegistry",
    "net/minecraft/core/MappedRegistry",
    "net/minecraft/core/DefaultedRegistry",
    "net/minecraft/core/DefaultedMappedRegistry",
    "net/minecraft/core/registries/BuiltInRegistries",
    "net/minecraft/server/Bootstrap",
];

/// The epoch's state for one run.
#[derive(Debug, Clone, Default)]
pub(crate) struct RegistryEpoch {
    /// The bridge's registry window, from the session's start. `None`: never
    /// opened (the interpreter, or a run off the pinned Fabric surface).
    window: Option<Arc<AtomicBool>>,
    /// A `RegistryEntryAddedCallback` event or alias table escaped for some
    /// registry.
    hooks_exposed: bool,
}

impl StdHost {
    /// Open the epoch at the start of a real Fabric session on the pinned
    /// surface, with the bridge's registry window. A second call keeps the
    /// first window: the epoch never reopens.
    pub fn open_registry_epoch(&mut self, window: Arc<AtomicBool>) {
        if self.registry_epoch.window.is_none() {
            self.registry_epoch.window = Some(window);
        }
    }

    /// Some registry's add event or alias table escaped. Closes the epoch.
    pub(crate) fn close_registry_epoch_for_hooks(&mut self) {
        self.registry_epoch.hooks_exposed = true;
    }

    /// Whether every key `registry` holds is either one of its captured
    /// vanilla entries or a registration this run observed (module docs).
    pub(crate) fn registry_keys_complete(&self, registry: &str) -> bool {
        let Some(&(_, content)) = COMPLETE.iter().find(|(id, _)| *id == registry) else {
            return false;
        };
        let epoch = &self.registry_epoch;
        epoch
            .window
            .as_ref()
            .is_some_and(|window| window.load(Ordering::Acquire))
            && !epoch.hooks_exposed
            && self.real_fabric_selection
            && !self.is_neoforge_game_classes()
            && self.unknown_host_call_count() == 0
            && REGISTRY_CLASSES
                .iter()
                .chain(std::iter::once(&content))
                .all(|class| self.pack_mixin_configs(class).is_empty())
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::runtime::{Host, MethodRef, Value, host_ids, host_optional, host_registry};

    const DEFAULTED: &str = "net/minecraft/core/DefaultedMappedRegistry";
    const MISSING: &str = "betterend:end_stone_smelter";

    fn member(owner: &str, name: &str, descriptor: &str) -> MethodRef {
        MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        }
    }

    fn get_optional() -> MethodRef {
        member(
            DEFAULTED,
            "getOptional",
            "(Lnet/minecraft/resources/Identifier;)Ljava/util/Optional;",
        )
    }

    fn open_host() -> (StdHost, Arc<AtomicBool>) {
        let mut host = StdHost::new().with_real_fabric_selection();
        let window = Arc::new(AtomicBool::new(true));
        host.open_registry_epoch(Arc::clone(&window));
        (host, window)
    }

    /// `getOptional` of `id` in `registry`: `Some(true)` present,
    /// `Some(false)` the empty `Optional`, `None` counted.
    fn lookup(host: &mut StdHost, registry: &str, id: &str) -> Option<bool> {
        let before = host.unknown_host_call_count();
        let answer = host
            .invoke_instance(
                &get_optional(),
                &host_registry::registry(registry),
                &[host_ids::identifier_of_text(id)],
            )
            .unwrap();
        if host.unknown_host_call_count() > before {
            return None;
        }
        Some(host_optional::optional_present(&answer).is_some())
    }

    fn contains_key(host: &mut StdHost, registry: &str, id: &str) -> Option<bool> {
        let before = host.unknown_host_call_count();
        let answer = host
            .invoke_instance(
                &member(
                    "net/minecraft/core/MappedRegistry",
                    "containsKey",
                    "(Lnet/minecraft/resources/Identifier;)Z",
                ),
                &host_registry::registry(registry),
                &[host_ids::identifier_of_text(id)],
            )
            .unwrap();
        (host.unknown_host_call_count() == before).then(|| answer == Value::Int(1))
    }

    #[test]
    fn open_epoch_answers_absence_in_complete_registries() {
        let (mut host, _window) = open_host();
        assert_eq!(lookup(&mut host, "minecraft:block", MISSING), Some(false));
        assert_eq!(lookup(&mut host, "minecraft:item", MISSING), Some(false));
        assert_eq!(
            contains_key(&mut host, "minecraft:block", MISSING),
            Some(false)
        );
        // Presence is the captured table's, as before.
        assert_eq!(
            lookup(&mut host, "minecraft:block", "minecraft:stone"),
            Some(true)
        );
        // A registry without a complete capture stays counted.
        assert_eq!(lookup(&mut host, "minecraft:fluid", MISSING), None);
    }

    #[test]
    fn any_counted_call_closes_the_epoch() {
        let (mut host, _window) = open_host();
        assert_eq!(lookup(&mut host, "minecraft:block", MISSING), Some(false));
        // A counted call the host cannot see the effects of.
        assert_eq!(lookup(&mut host, "minecraft:fluid", MISSING), None);
        assert_eq!(lookup(&mut host, "minecraft:block", MISSING), None);
        assert_eq!(
            lookup(&mut host, "minecraft:block", "minecraft:stone"),
            Some(true)
        );
    }

    #[test]
    fn the_epoch_needs_an_open_bridge_window() {
        let mut host = StdHost::new().with_real_fabric_selection();
        assert_eq!(lookup(&mut host, "minecraft:block", MISSING), None);
        let (mut host, window) = open_host();
        window.store(false, Ordering::Release);
        assert_eq!(lookup(&mut host, "minecraft:block", MISSING), None);
        // Without the real Fabric selection nothing opens it either.
        let mut host = StdHost::new();
        host.open_registry_epoch(Arc::new(AtomicBool::new(true)));
        assert_eq!(lookup(&mut host, "minecraft:block", MISSING), None);
    }

    #[test]
    fn escaped_registry_hooks_close_the_epoch() {
        let (mut host, _window) = open_host();
        host.expose_registry_hooks(&host_registry::registry("minecraft:sound_event"));
        assert_eq!(lookup(&mut host, "minecraft:block", MISSING), None);
    }

    #[test]
    fn a_selected_mixin_on_registry_or_content_classes_closes_the_epoch() {
        for target in [
            "net/minecraft/core/MappedRegistry",
            "net/minecraft/core/registries/BuiltInRegistries",
            "net/minecraft/world/level/block/Blocks",
        ] {
            let mut host = StdHost::new()
                .with_real_fabric_selection()
                .with_pack_mixin_targets(BTreeMap::from([(
                    target.to_owned(),
                    vec![("other.mixins.json".to_owned(), false)],
                )]));
            host.open_registry_epoch(Arc::new(AtomicBool::new(true)));
            assert_eq!(
                lookup(&mut host, "minecraft:block", MISSING),
                None,
                "{target}"
            );
        }
        // A Mixin into Items leaves the block registry's epoch alone.
        let mut host = StdHost::new()
            .with_real_fabric_selection()
            .with_pack_mixin_targets(BTreeMap::from([(
                "net/minecraft/world/item/Items".to_owned(),
                vec![("other.mixins.json".to_owned(), false)],
            )]));
        host.open_registry_epoch(Arc::new(AtomicBool::new(true)));
        assert_eq!(lookup(&mut host, "minecraft:block", MISSING), Some(false));
        assert_eq!(lookup(&mut host, "minecraft:item", MISSING), None);
    }

    #[test]
    fn an_observed_registration_is_present_inside_the_epoch() {
        let (mut host, _window) = open_host();
        let block = Value::Host(crate::runtime::HostRef::new(
            crate::runtime::HostKind::JarObject,
            "net/minecraft/world/level/block/Block#1",
        ));
        host.record_observed_registry("minecraft:block", MISSING.to_owned(), block);
        assert_eq!(lookup(&mut host, "minecraft:block", MISSING), Some(true));
        assert_eq!(
            lookup(&mut host, "minecraft:block", "betterend:other"),
            Some(false)
        );
    }
}

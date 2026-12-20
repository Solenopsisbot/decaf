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
//! * The registry's vanilla key set is a complete capture: a real
//!   `BuiltInRegistries.<REGISTRY>.keySet()` taken after `Bootstrap.bootStrap()`
//!   on Java 25 from the pinned 26.3 server jar. Only `minecraft:block`
//!   (`vanilla_blocks::is_registered_id`, 1,286 ids) and `minecraft:item`
//!   (`vanilla_items::is_vanilla_item_id`, 1,658 ids) qualify. A list of a
//!   content class's fields is *not* a capture: 26.3's `Blocks` registers 408
//!   blocks through its `ColorCollection` and `WeatheringCopperCollection`
//!   fields (`minecraft:white_wool`, the beds, the copper chests) that no
//!   `Block` field names, so absence is read only off the key-set capture
//!   ([`StdHost::registry_lacks`]), never off the field list.
//! * The run is a real Fabric selection on the pinned surface. The HotSpot
//!   bridge opens the epoch ([`StdHost::open_registry_epoch`]) with its
//!   registry window, and the window closes on any bridge refusal, off-thread
//!   dispatch or second identity (`SessionLedger::close_registry_window`).
//!   The interpreter never opens it.
//! * No call has been counted since the run began. This is a latch, not a
//!   level: [`StdHost::rewind_unknown_calls`] can lower the count again (a
//!   discarded tooltip probe), so the first counted call it rewinds closes the
//!   epoch for good ([`StdHost::latch_registry_epoch_counted`]). Any counted call may have
//!   had registration effects the host did not see: a counted
//!   `Registry.register`, a Fabric API counted shim, a counted builder's
//!   `build`, or a game method that would have run a jar callback. This is
//!   deliberately coarse. Proving a counted member free of registration
//!   effects would take a whole-program call graph, and a list of exempt
//!   members would be exemption by name.
//! * No `RegistryEntryAddedCallback` event or alias table has escaped
//!   ([`StdHost::expose_registry_hooks`]) for any registry. A listener on one
//!   registry can register into another, and the host does not run listeners.
//! * The selected Mixin plan cannot have changed what bootstrap registered
//!   or how a lookup reads the map. On HotSpot this is the loader's gate, not
//!   this module's: `decaf-hotspot`'s `Plan::open` opens the epoch only when
//!   the pack's whole selected plan hashes to Fabric API 0.168.0's own
//!   (`root_plan`, pinned by a launch test there). Fabric API's own plan *does*
//!   target these classes, and each target is sound for its own reason:
//!   - `fabric-registry-sync-v0` 8.0.7 `MappedRegistryMixin` redirects the
//!     id passed to `get`/`getValue`/`containsKey` (and the `ResourceKey`
//!     forms) through its alias table. The table is empty unless something
//!     calls `addAlias`: across all of Fabric API's nested jars only
//!     `FabricRegistry` and the Mixin itself name it. A mod's `addAlias`
//!     call closes the epoch ([`StdHost::expose_registry_hooks`] from
//!     `invoke_instance`), and if it ever reached the host some other way it
//!     would be an unmodelled call, which counts. If a future pack could fill
//!     the table without either, its plan must not open the epoch.
//!   - `BlocksMixin`, `BootstrapMixin`, `BuiltInRegistriesMixin` and the
//!     registry-sync freeze hooks: the bootstrap pass counts them today, and
//!     a count closes the epoch. Work that runs or proves any of them instead
//!     must show it registers nothing the host does not observe.
//!
//!   The interpreter-fed check here ([`StdHost::pack_mixin_configs`] on the
//!   registry classes, `BuiltInRegistries`, `Bootstrap`, `Blocks`, `Items`) is
//!   defence in depth: that map is empty on the HotSpot launch.
//! * The run is not on NeoForge's game classes.
//!
//! Presence never needs the epoch. An observed row or a captured vanilla
//! entry is in the registry whatever else ran, because 26.3 registries never
//! remove entries during mod initialization.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::runtime::{Host, StdHost};

/// The registries whose complete vanilla key set the host captured: the
/// registry id, its content class, and the captured `keySet()` membership.
const COMPLETE: &[(&str, &str, fn(&str) -> bool)] = &[
    (
        "minecraft:block",
        "net/minecraft/world/level/block/Blocks",
        crate::runtime::vanilla_blocks::is_registered_id,
    ),
    (
        "minecraft:item",
        "net/minecraft/world/item/Items",
        crate::runtime::vanilla_items::is_vanilla_item_id,
    ),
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
    /// A counted call was rewound away (module docs): the count may read zero
    /// again, but the epoch stays closed.
    counted: bool,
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

    /// Whether the bridge offered this run the epoch. A diagnostic for the
    /// HotSpot launch report (`fabric_boot.registry_epoch_offered`), which pins
    /// the loader's plan gate; it says nothing about whether the epoch is
    /// still open.
    pub fn registry_epoch_offered(&self) -> bool {
        self.registry_epoch.window.is_some()
    }

    /// Some registry's add event or alias table escaped. Closes the epoch.
    pub(crate) fn close_registry_epoch_for_hooks(&mut self) {
        self.registry_epoch.hooks_exposed = true;
    }

    /// [`StdHost::rewind_unknown_calls`] is dropping counted calls. Closes
    /// the epoch for the rest of the run.
    pub(crate) fn latch_registry_epoch_counted(&mut self) {
        self.registry_epoch.counted = true;
    }

    /// Whether `registry` exactly lacks `id`: the epoch is open for it and
    /// `id` is not in its captured vanilla key set. The caller has already
    /// found no observed registration of `id`; every other key the registry
    /// can hold is one of those two (module docs).
    pub(crate) fn registry_lacks(&self, registry: &str, id: &str) -> bool {
        let Some(&(_, content, captured)) = COMPLETE.iter().find(|(r, ..)| *r == registry) else {
            return false;
        };
        !captured(id) && self.registry_epoch_open(content)
    }

    /// The epoch's run-wide conditions, plus no selected Mixin on `content`.
    fn registry_epoch_open(&self, content: &str) -> bool {
        let epoch = &self.registry_epoch;
        epoch
            .window
            .as_ref()
            .is_some_and(|window| window.load(Ordering::Acquire))
            && !epoch.hooks_exposed
            && !epoch.counted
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

    /// P6 review P1-1: 26.3 registers 408 blocks through `Blocks`'
    /// `ColorCollection` and `WeatheringCopperCollection` fields, none of them
    /// a `Block` field. Inside an open epoch none may be answered absent: they
    /// are in the captured key set, so the lookup stays counted.
    #[test]
    fn a_collection_block_is_never_absent_inside_the_epoch() {
        for id in [
            "minecraft:white_wool",
            "minecraft:red_bed",
            "minecraft:copper_chest",
            "minecraft:waxed_weathered_copper_door",
        ] {
            let (mut host, _window) = open_host();
            assert!(!host.registry_lacks("minecraft:block", id), "{id}");
            assert_eq!(contains_key(&mut host, "minecraft:block", id), None, "{id}");
            let (mut host, _window) = open_host();
            assert_eq!(lookup(&mut host, "minecraft:block", id), None, "{id}");
        }
        // The same host still answers a real miss absent.
        let (host, _window) = open_host();
        assert!(host.registry_lacks("minecraft:block", MISSING));
        // An item with no `Items` field of its own is in the item capture too.
        assert!(!host.registry_lacks("minecraft:item", "minecraft:copper_block"));
    }

    /// The count check is a latch: a rewind that drops the only counted call
    /// leaves the epoch closed.
    #[test]
    fn a_rewound_count_keeps_the_epoch_closed() {
        let (mut host, _window) = open_host();
        let mark = host.unknown_calls_mark();
        assert_eq!(lookup(&mut host, "minecraft:fluid", MISSING), None);
        host.rewind_unknown_calls(mark);
        assert_eq!(host.unknown_host_call_count(), 0);
        assert!(!host.registry_lacks("minecraft:block", MISSING));
        assert_eq!(lookup(&mut host, "minecraft:block", MISSING), None);
        // A rewind that drops nothing closes nothing.
        let (mut host, _window) = open_host();
        let mark = host.unknown_calls_mark();
        host.rewind_unknown_calls(mark);
        assert_eq!(lookup(&mut host, "minecraft:block", MISSING), Some(false));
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

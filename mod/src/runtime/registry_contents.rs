//! What a registry marker iterates over.
//!
//! The host models a game registry as a `Registry` handle keyed by its id
//! (`host_registry.rs`), and records the entries a jar registers into it. A real `MappedRegistry.iterator()` yields
//! every value registered in that registry; the only entries this runtime has
//! values for are the ones the jar registered, so that is what the iterator
//! yields, in registration order.
//!
//! The game's own entries (vanilla's ~140 entity types for
//! `minecraft:entity_type`) are not materialised, because the host has no
//! `EntityType` objects to hand out and inventing them would be worse than an
//! empty iteration. So walking a registry the jar did not build itself
//! (`StdHost::jar_registries`: every vanilla one, and any other jar's) is
//! counted, never answered as complete (#182 P3: Java 25 answers `true` for
//! `BuiltInRegistries.ITEM.iterator().hasNext()`), and still walks the
//! entries the jar registered, so the entrypoint goes on. A registry the jar
//! built and registered holds only what the jar registers into it: its walk
//! is exact.
//! Before this, the call answered null, and `Iterator.hasNext` on it failed the
//! whole entrypoint (`entity-view-distance`'s `main`), which is what
//! `docs/in-game-survey.md` records.

use crate::runtime::StdHost;
use std::collections::{BTreeMap, BTreeSet};

/// The entries of one registry that have no known order among each other.
#[derive(Clone, Debug, Default)]
pub struct UnorderedIds {
    /// The ids registered in loops whose order Java does not fix (a walk of a `HashSet` keyed by
    /// identity hash, or of a salted `Set.of`), by loop. The ids of one loop have no known order.
    pub loops: BTreeMap<i32, BTreeSet<String>>,
    /// The launcher could not tell which loops an entry was registered in: it can be in any with
    /// any other, so no two entries have a known order.
    pub unread: bool,
}

/// Stands for every registry in `unordered_registrations`. No registry has this id.
const EVERY: &str = "";

impl StdHost {
    /// The launcher found that `ids` were registered into `registry` in different steps of the loop
    /// numbered `of`, whose order Java does not fix.
    pub fn registered_in_no_order(
        &mut self,
        registry: &str,
        of: i32,
        ids: impl IntoIterator<Item = String>,
    ) {
        self.unordered_registrations
            .entry(registry.to_owned())
            .or_default()
            .loops
            .entry(of)
            .or_default()
            .extend(ids);
    }

    /// The launcher could not find out in which loops something was registered into `registry`, or
    /// into which registry it was (`None`). Nothing later takes this back.
    pub fn registration_order_not_read(&mut self, registry: Option<&str>) {
        self.unordered_registrations
            .entry(registry.unwrap_or(EVERY).to_owned())
            .or_default()
            .unread = true;
    }

    /// What is known to have no order in `registry`.
    pub(crate) fn unordered_in(&self, registry: &str) -> Option<&UnorderedIds> {
        let every = self.unordered_registrations.get(EVERY);
        every.or_else(|| self.unordered_registrations.get(registry))
    }

    /// Whether every entry the jar registered into `registry` so far has a known place among the
    /// others. While this is false, a walk of the registry, a numeric id or `byId` has no one answer
    /// and is counted.
    pub fn registry_order_known(&self, registry: &str) -> bool {
        self.unordered_in(registry).is_none()
    }
}

/// The values registered into registry `id`, in registration order.
pub(crate) fn values(host: &StdHost, id: &str) -> Vec<crate::runtime::Value> {
    host.registrations
        .iter()
        .filter(|entry| entry.registry == id)
        .map(|entry| entry.value.clone())
        .collect()
}

/// Whether `owner` names one of the registry interfaces a registry marker is
/// called through.
pub(crate) fn is_registry_owner(owner: &str) -> bool {
    matches!(
        owner,
        "net/minecraft/core/Registry"
            | "net/minecraft/core/DefaultedRegistry"
            | "net/minecraft/core/WritableRegistry"
            | "net/minecraft/core/MappedRegistry"
            | "net/minecraft/core/DefaultedMappedRegistry"
    )
}

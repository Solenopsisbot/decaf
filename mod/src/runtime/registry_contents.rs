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
use std::collections::BTreeSet;
use std::ops::Range;

/// The registrations that have no known order among each other.
#[derive(Clone, Debug, Default)]
pub(crate) struct Unordered {
    /// Runs of rows registered from hash tables whose order Java does not fix (a `HashSet` keyed by
    /// identity hash, a salted `Set.of`). In order, and none overlaps another.
    runs: Vec<Range<usize>>,
    /// The registries of rows whose registering code the launcher could not read.
    unread: BTreeSet<String>,
}

/// The entries of one registry that have no known order among each other.
#[derive(Clone, Debug, Default)]
pub struct UnorderedIds {
    /// The ids of each run. The ids of one run have no known order.
    pub runs: Vec<BTreeSet<String>>,
    /// It is not known where an entry was registered: no two entries have a known order.
    pub unread: bool,
}

/// Stands for every registry in `Unordered::unread`. No registry has this id.
const EVERY: &str = "";

impl StdHost {
    /// The launcher found that these rows of `registrations` were registered from hash tables whose
    /// order Java does not fix, or between such rows. A run that overlaps others joins them.
    pub fn registered_in_no_order(&mut self, mut rows: Range<usize>) {
        let runs = &mut self.unordered_registrations.runs;
        let mut later = Vec::new();
        while let Some(run) = runs.pop() {
            if run.end <= rows.start {
                runs.push(run);
                break;
            }
            if run.start >= rows.end {
                later.push(run);
            } else {
                rows = rows.start.min(run.start)..rows.end.max(run.end);
            }
        }
        runs.push(rows);
        runs.extend(later.into_iter().rev());
    }

    /// The launcher could not find out how something was registered into `registry`, or into which
    /// registry it was (`None`). Nothing later takes this back.
    pub fn registration_order_not_read(&mut self, registry: Option<&str>) {
        let unread = &mut self.unordered_registrations.unread;
        unread.insert(registry.unwrap_or(EVERY).to_owned());
    }

    /// The runs of `registrations` that have no known order.
    pub fn runs_in_no_order(&self) -> &[Range<usize>] {
        &self.unordered_registrations.runs
    }

    /// What is known to have no order in `registry`. A run with one entry of it leaves the
    /// registry's own order as it is.
    pub(crate) fn unordered_in(&self, registry: &str) -> Option<UnorderedIds> {
        let Unordered { runs, unread } = &self.unordered_registrations;
        let ids = |run: &Range<usize>| -> Vec<&crate::runtime::RegistryEntry> {
            let rows = self.registrations.get(run.clone()).unwrap_or_default();
            rows.iter().filter(|row| row.registry == registry).collect()
        };
        let runs: Vec<BTreeSet<String>> = runs
            .iter()
            .map(ids)
            .filter(|rows| rows.len() > 1)
            .map(|rows| rows.iter().map(|row| row.id.clone()).collect())
            .collect();
        let unread = unread.contains(EVERY) || unread.contains(registry);
        (unread || !runs.is_empty()).then_some(UnorderedIds { runs, unread })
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

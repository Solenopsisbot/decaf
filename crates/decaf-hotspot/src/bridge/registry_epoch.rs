//! The bridge's half of the host's registry epoch (`horizon-native-java`'s
//! `registry_epoch.rs`): when the host may answer that a built-in registry
//! lacks an id. The bridge only offers the epoch, with this session's registry
//! window; the host decides each lookup.
use super::*;

impl State {
    /// Offer the host's registry epoch with this session's registry window.
    ///
    /// `Plan::open` calls it only when the pack's whole selected Mixin plan is
    /// Fabric API 0.168.0's own (`root_plan` `71fd5852…`, pinned by the
    /// `fabric_api_audit` launch tests on both sides of that hash). That plan
    /// does target the registry classes, and the host's module docs give the
    /// argument for each target: `MappedRegistryMixin`'s alias redirect reads
    /// an empty table unless something calls `addAlias`, which closes the
    /// epoch, and its bootstrap Mixins (`BlocksMixin`, `BootstrapMixin`,
    /// `BuiltInRegistriesMixin`) are counted, which closes it too. Any other
    /// plan may carry a Mixin that changes what bootstrap registers or how a
    /// lookup reads the map, so it is never offered the epoch.
    ///
    /// Called before any entrypoint, when nothing has been counted or
    /// refused. Off the pinned surface, or without the registry-sync model,
    /// nothing is offered.
    pub(crate) fn open_registry_epoch(&mut self) {
        if self.registry_initialization.is_none()
            || !self.facts.pinned_fabric_surface()
            || !self.routes.uses_facts(&self.facts)
        {
            return;
        }
        let window = self
            .ledger
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .registry_window();
        self.backend.host().open_registry_epoch(window);
    }
}

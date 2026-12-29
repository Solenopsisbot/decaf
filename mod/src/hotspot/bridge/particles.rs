//! `FabricParticleTypes.simple()`, as a new object of Fabric's own class.
//!
//! WorldWeaver, Beautify and Farmer's Delight register one with
//! `(SimpleParticleType) Registry.register(BuiltInRegistries.PARTICLE_TYPE, id, simple())`. The host
//! made one on the client only, so on a server the call counted, `register` counted for its
//! placeholder, and the cast refused.
//!
//! `hotspot_api/particles.rs` says what the call does and when the launch's Mixins leave it alone.
//! The object is a bare one of the shim's `FabricParticleTypes$1`: identity, class, `equals` and
//! `hashCode` are Java's own. Its members go to the host, which counts what it does not answer.
use super::*;

/// `FabricParticleTypes.simple()` or `simple(boolean)`. `complex` takes codecs, and stays the host's.
pub(super) fn candidate(route: &Route) -> bool {
    route.kind == RouteKind::Static
        && route.member.owner == "net/fabricmc/fabric/api/particle/v1/FabricParticleTypes"
        && route.member.name == "simple"
}

impl State {
    /// The new object. `None` leaves the call to its route, which counts it on a server.
    pub(super) fn fabric_particle<'l>(
        &mut self,
        route: &Route,
        values: &[Value],
    ) -> Option<Produced<'l>> {
        if self.backend.host_only || !self.pinned_fabric_surface() {
            return None;
        }
        let value = self
            .backend
            .model_context()
            .new_fabric_simple_particle(&route.member, values)?;
        self.backend.host_calls += 1;
        Some(Produced::Value(value, Arc::clone(&route.result)))
    }
}

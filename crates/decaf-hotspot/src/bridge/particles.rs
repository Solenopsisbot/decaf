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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::facts::Shim;

    /// The object's class alone gives a handle no Java class: a server's own, on other facts, or a
    /// jar's object that names it.
    #[test]
    fn only_a_made_particle_on_the_pinned_surface_has_a_class() {
        let class = hotspot_api::FABRIC_SIMPLE_PARTICLE;
        let mut facts = Facts::default();
        facts.insert_class(class, Shim::default());
        let mut state = State::new(StdHost::with_counted_history(), facts);
        for handle in [
            HostRef::new(HostKind::ParticleType, "simple/0/0/"),
            HostRef::new(HostKind::ParticleType, "complex/1/0/"),
            HostRef::new(HostKind::JarObject, format!("{class}#01")),
        ] {
            assert!(state.exact_shim_class(&handle).is_none(), "{handle:?}");
        }
    }
}

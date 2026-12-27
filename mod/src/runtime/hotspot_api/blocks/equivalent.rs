//! What is proved about the state-graph classes from outside the block rules' own
//! reading of a Mixin.
//!
//! `hooks.rs` counts a block when a selected Mixin replaces code its state graph is
//! built through. A replacement can still be the same function: ferritecore's and
//! modernfix's state containers are meant to be. And a Mixin that passes those rules
//! can still bring a config plugin that edits the class itself. Both need more than
//! the Mixin's own class (its helper classes and plugin, the other selected Mixins,
//! who else can reach what it adds), so both take the host: `crate::runtime::graph_mixins` has
//! the proofs, their conditions and where they come from. They are worked out once, when
//! the launch hands its selection to the host, so an answer never changes after that.
use super::StdHost;

/// Whether `mixin` (internal name), as this launch applies it to `target`, is proved to
/// leave the state graph as vanilla 26.3 builds and answers it: the set of states and
/// their order, `getOwner`, `any`, the default state, `getBlock`, `hasProperty`,
/// `setValue`, `trySetValue`, and `getValue` of anything but an `Integer` above 127.
/// False for a Mixin, version or helper class the proof does not know.
///
/// Only [`super::hooks`] may ask: its graph rule, and its rule for `getBlock` of a state known by
/// its block id. ferritecore boxes an `Integer` above 127 anew
/// on every `getValue`, vanilla keeps one box, so `StdHost::state_value` answers none of
/// those. `isAir` is not covered.
pub(super) fn proven(host: &StdHost, target: &str, mixin: &str) -> bool {
    host.graph_mixin_proven(target, mixin)
}

/// Whether the config plugin that lists `mixin` leaves `target`'s bytecode alone: its
/// `preApply` and `postApply` are handed the class being woven and may rewrite any of it.
/// Asked of every selected Mixin on a graph or property class, whatever the Mixin does.
///
/// True only for a config without a plugin, a plugin whose two bodies are empty, and one
/// whose exact bytes were read and pinned. False for a plugin that is unknown or
/// unreadable. The launch's per-target checks must also accept this Mixin.
pub(super) fn plugin_edits_harmless(host: &StdHost, target: &str, mixin: &str) -> bool {
    host.mixin_plugin_edits_harmless(mixin)
        && match host.game_mixins() {
            crate::runtime::GameMixins::Selected(s) => s.on(target).iter().any(|m| {
                m.summary.mixin == mixin && (m.summary.opaque.is_none() || m.empty_mixin_chain)
            }),
            crate::runtime::GameMixins::Absent => true,
            crate::runtime::GameMixins::Pending => false,
        }
}

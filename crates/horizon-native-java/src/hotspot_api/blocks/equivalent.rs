//! What is proved about the state-graph classes from outside the block rules' own
//! reading of a Mixin.
//!
//! `hooks.rs` counts a block when a selected Mixin replaces code its state graph is
//! built through. A replacement can still be the same function: ferritecore's and
//! modernfix's state containers are meant to be. And a Mixin that passes those rules
//! can still bring a config plugin that edits the class itself. Both need more than
//! the Mixin's own class (its helper classes and plugin, the other selected Mixins,
//! who else can reach what it adds), so both take the host.
use super::StdHost;

/// Whether `mixin` (internal name), as this launch applies it to `target`, is proved to
/// leave the state graph as vanilla 26.3 builds and answers it: the set of states and
/// their order, `getOwner`, `any`, the default state, `getBlock`, `hasProperty`,
/// `setValue` and `trySetValue`. Nothing is proved yet.
///
/// Only [`super::hooks`]' graph rule may ask. `getValue` is not covered (ferritecore
/// boxes an `Integer` above 127 anew on every read, vanilla keeps one box), nor `isAir`.
pub(super) fn proven(_host: &StdHost, _target: &str, _mixin: &str) -> bool {
    false
}

/// Whether the config plugin that lists `mixin` leaves `target`'s bytecode alone: its
/// `preApply` and `postApply` are handed the class being woven and may rewrite any of it.
/// Asked of every selected Mixin on a graph or property class, whatever the Mixin does.
///
/// UNCHECKED: this answers `true` for every plugin until lane E1 fills it, so a plugin
/// that edits a graph class is not noticed yet. No rule looked at plugin edits before.
pub(super) fn plugin_edits_harmless(_host: &StdHost, _target: &str, _mixin: &str) -> bool {
    true
}

//! Mixins proved to leave a state-graph class answering as vanilla's.
//!
//! The block rules (`hooks.rs`, `mixins.rs`) count a block when a selected Mixin
//! replaces code its state graph is built or read through. A replacement can still
//! be the same function: ferritecore's and modernfix's state containers are meant to
//! be. A pair listed here has that proved for one exact class file, so the rules skip
//! it. The digest is of the Mixin's own class bytes, so a proof that rests on other
//! mod classes has to pin those too.

/// Whether `mixin` (internal name), the class with this SHA-256, woven into `target`
/// leaves every member of `target` with vanilla 26.3's results and effects on the
/// graph. Nothing is proved yet.
pub(super) fn proven(_target: &str, _mixin: &str, _class_sha256: &[u8; 32]) -> bool {
    false
}

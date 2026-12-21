//! Which Mixins the block rules have to judge.
//!
//! Real Fabric weaves every selected Mixin, and a HotSpot launch none that targets a
//! game class, so a rule about such a class is a statement about each Mixin selected
//! for it. The one selection is the launch's own: what real Mixin chose once every
//! config plugin had answered ([`HostContext::mixin_selection`], docs/hotspot/mixin.md,
//! "Asking which mixins a class has"). The runtime's index alone would leave out a
//! Mixin whose plugin Decaf's interpreter can't run (w1220-p1b graphs review P1-1:
//! ferritecore's and modernfix's state-graph Mixins).
use super::*;
use crate::runtime::GameMixins;

impl HostContext<'_, '_> {
    /// The Mixins a rule about `target` (internal name) has to judge, or `None` while
    /// they are not known, when the rule has to count.
    ///
    /// A Mixin whose plugin's decision is not certain is listed like the others: real
    /// Fabric may weave it, so it is judged as if it did. The rules only ever ask
    /// whether a Mixin changes vanilla's answer, and an answer that holds with the
    /// Mixin and without it is right either way.
    ///
    /// Without a launch ([`GameMixins::Absent`]: the interpreter, unit tests) nothing
    /// hands a selection over, and the runtime's own index stands.
    pub(super) fn judged_mixins(&self, target: &str) -> Option<Vec<String>> {
        let decided = self.mixin_selection(target);
        match (self.runtime.host.game_mixins(), decided) {
            (GameMixins::Pending, _) | (GameMixins::Selected(_), None) => None,
            (_, Some(rows)) => Some(rows.into_iter().map(|row| row.name).collect()),
            (GameMixins::Absent, None) => Some(self.runtime.selected_mixins_targeting(target)),
        }
    }

    /// Whether `mixin` on `target` is proved to change nothing ([`equivalent::proven`]).
    /// Asked for every graph class of every block, so each pair is hashed once.
    pub(super) fn proven_equivalent(&self, target: &str, mixin: &str) -> bool {
        let key = (target.to_owned(), mixin.to_owned());
        let mut memo = self
            .runtime
            .mixin_index
            .cache
            .equivalent_mixins
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *memo.entry(key).or_insert_with(|| {
            self.runtime
                .class(mixin)
                .filter(|file| file.meta.reparsable && !file.raw.is_empty())
                .is_some_and(|file| {
                    let digest = <sha2::Sha256 as sha2::Digest>::digest(&file.raw[..]);
                    equivalent::proven(target, mixin, &digest.into())
                })
        })
    }
}

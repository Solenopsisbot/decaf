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

    /// What [`equivalent`] says of `mixin` on the graph class `target`. Asked for every
    /// graph class of every block, so each pair is worked out once: the selection
    /// [`Self::judged_mixins`] listed the pair from, and its classes, stay as they are.
    pub(super) fn graph_proofs(&self, target: &str, mixin: &str) -> GraphProofs {
        let memo = &self.runtime.mixin_index.cache.graph_proofs;
        let key = (target.to_owned(), mixin.to_owned());
        if let Some(&known) = memo.lock().unwrap_or_else(|p| p.into_inner()).get(&key) {
            return known;
        }
        let host = &*self.runtime.host;
        let proofs = GraphProofs {
            proven: equivalent::proven(host, target, mixin),
            plugin_harmless: equivalent::plugin_edits_harmless(host, target, mixin),
        };
        memo.lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(key, proofs);
        proofs
    }
}

/// See [`HostContext::graph_proofs`].
#[derive(Debug, Clone, Copy)]
pub(crate) struct GraphProofs {
    /// [`equivalent::proven`]: the graph rule skips the Mixin.
    pub(super) proven: bool,
    /// [`equivalent::plugin_edits_harmless`]: if not, every answer the class gives counts.
    pub(super) plugin_harmless: bool,
}

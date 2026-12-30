//! The two pack-wide verdicts of the shape gate, kept for the next shape call.
//!
//! A shape call through `HostSession::dispatch` asks [`Runtime::shape_geometry_blocked`] and
//! [`Runtime::shape_geometry_proven`] several times, and each reads the selected Mixins of every
//! geometry class again. A mod that builds its shapes at class initialization makes tens of
//! thousands of such calls. Neither verdict depends on the call, its operands or the model heap:
//! they read parsed classes, the launch's selection with its proofs, and the launch's Mixin
//! decisions. Each is kept in the runtime that proved it, which borrows its jar's classes for as
//! long as it lives, and only while everything else it read ([`Inputs`]) is still installed.
//!
//! Only the verdicts are kept. Every call still asks the gate, is counted by its caller, and has
//! its own shape compared (`voxel_shape::mixin_compared`). Nothing is kept while the selection is
//! pending, or for a host whose class precedence is not known.
//!
//! The identity checks in [`Inputs`] detect replacement. If a future proof reads a selection,
//! decision or index field that can change in place, include that field's value in the key.
//! For example, the current proofs do not read `Selection::late`.
//!
//! In this crate's unit tests every kept answer is proved again and compared.

use crate::runtime::class_precedence::HostClassPrecedence;
use crate::runtime::interface_mixins::SharedRuntimeCache;
use crate::runtime::{GameMixins, Host, LaunchMixinDecisions, Runtime, StdHost};
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::sync::{Arc, Weak};

/// Which verdict: its slot in [`Known::answers`].
#[derive(Clone, Copy, Debug)]
pub(super) enum Verdict {
    /// [`Runtime::shape_geometry_blocked`].
    Blocked,
    /// [`Runtime::shape_geometry_proven`].
    Proven,
}

/// What the kept verdicts were proved from. An allocation is known by a `Weak`: it keeps the
/// address from being used again and none of the contents alive.
#[derive(Debug)]
struct Inputs {
    /// The selection, with its graph proofs, plugin verdicts and incomplete targets.
    selection: Weak<GameMixins>,
    /// Compared as well as `index`, which stays when empty decisions are first installed or
    /// cleared (`RuntimeMixinState::follow_launch_decisions`).
    decisions: Option<Weak<LaunchMixinDecisions>>,
    index: Weak<SharedRuntimeCache>,
    /// `LinkedClassTable::cache_id` of the runtime's table and of the host's, which decides
    /// whether a linked class takes the place of a modelled one.
    linked: [u64; 2],
    precedence: HostClassPrecedence,
    own_loader_classes: BTreeSet<String>,
}

impl Inputs {
    fn of<H: Host>(
        runtime: &Runtime<'_, H>,
        host: &StdHost,
        precedence: HostClassPrecedence,
    ) -> Self {
        Self {
            selection: Arc::downgrade(&host.game_mixins),
            decisions: runtime.mixin_index.launch.as_ref().map(Arc::downgrade),
            index: Arc::downgrade(&runtime.mixin_index.cache),
            linked: [runtime.linked.cache_id(), host.linked_classes.cache_id()],
            precedence,
            own_loader_classes: host.own_loader_classes.clone(),
        }
    }

    fn installed<H: Host>(
        &self,
        runtime: &Runtime<'_, H>,
        host: &StdHost,
        precedence: HostClassPrecedence,
    ) -> bool {
        fn same<T>(known: &Weak<T>, now: &Arc<T>) -> bool {
            std::ptr::eq(known.as_ptr(), Arc::as_ptr(now))
        }
        same(&self.selection, &host.game_mixins)
            && match (&self.decisions, &runtime.mixin_index.launch) {
                (Some(known), Some(now)) => same(known, now),
                (None, None) => true,
                _ => false,
            }
            && same(&self.index, &runtime.mixin_index.cache)
            && self.linked == [runtime.linked.cache_id(), host.linked_classes.cache_id()]
            && self.precedence == precedence
            && self.own_loader_classes == host.own_loader_classes
    }
}

#[derive(Debug)]
struct Known {
    inputs: Inputs,
    /// By [`Verdict`]; `None` until asked.
    answers: [Option<bool>; 2],
}

/// See the module docs. One per runtime (`RuntimeMixinState::shape_verdicts`).
#[derive(Debug, Default)]
pub(crate) struct ShapeVerdicts {
    known: RefCell<Option<Known>>,
    #[cfg(test)]
    proofs: std::cell::Cell<usize>,
}

impl ShapeVerdicts {
    #[cfg(debug_assertions)]
    pub(crate) fn is_empty(&self) -> bool {
        let empty = self.known.borrow().is_none();
        #[cfg(test)]
        {
            empty && self.proofs.get() == 0
        }
        #[cfg(not(test))]
        {
            empty
        }
    }

    pub(crate) fn clear(&mut self) {
        if self.known.get_mut().is_some() {
            *self.known.get_mut() = None;
        }
        #[cfg(test)]
        {
            self.proofs.set(0);
        }
    }
}

#[cfg(test)]
impl ShapeVerdicts {
    /// How many verdicts were proved and kept, not counting the tests' second proofs.
    pub(crate) fn proofs(&self) -> usize {
        self.proofs.get()
    }
}

impl<H: Host> Runtime<'_, H> {
    /// The kept answer for `verdict`, or `prove`'s, which is then kept.
    pub(super) fn kept_shape_verdict(
        &self,
        verdict: Verdict,
        prove: impl Fn(&Self) -> bool,
    ) -> bool {
        let (Some(host), Some(precedence)) =
            (self.host.as_std_host(), self.host.class_precedence_key())
        else {
            return prove(self);
        };
        if matches!(host.game_mixins(), GameMixins::Pending) {
            return prove(self);
        }
        let memo = &self.mixin_index.shape_verdicts;
        let slot = verdict as usize;
        let kept = memo
            .known
            .borrow()
            .as_ref()
            .filter(|known| known.inputs.installed(self, host, precedence))
            .and_then(|known| known.answers[slot]);
        if let Some(answer) = kept {
            #[cfg(test)]
            assert_eq!(answer, prove(self), "a stale {verdict:?} shape verdict");
            return answer;
        }
        // Not borrowed while proving.
        let answer = prove(self);
        let mut known = memo.known.borrow_mut();
        if !known
            .as_ref()
            .is_some_and(|known| known.inputs.installed(self, host, precedence))
        {
            *known = Some(Known {
                inputs: Inputs::of(self, host, precedence),
                answers: [None; 2],
            });
        }
        if let Some(known) = known.as_mut() {
            known.answers[slot] = Some(answer);
        }
        #[cfg(test)]
        memo.proofs.set(memo.proofs.get() + 1);
        answer
    }
}

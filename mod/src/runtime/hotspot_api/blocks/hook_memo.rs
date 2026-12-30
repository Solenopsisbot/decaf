//! Verdicts of [`HostContext::block_hooks`], kept for the next constructor of the same
//! superclass chain.
//!
//! A pack makes thousands of blocks, many over the same chain, and each constructor proved
//! every selected Mixin on that chain and on the state graph again. A verdict reads parsed
//! classes, the launch's selection and the launch's Mixin decisions: nothing a block, a
//! call or the model heap can change. It is kept in the runtime that proved it, which
//! borrows its jar's classes for as long as it lives, and only while everything else it
//! read ([`Inputs`]) is still installed. When a judged class's Mixins or the interfaces they
//! add are not known, the verdict is not kept. A pinned helper class that is not known only
//! fails its pin, and can become known only with other inputs. Counting is the caller's, for
//! every constructor.
//!
//! The proof must remain independent of mutable selection flags. In particular,
//! it currently does not consult `Selection::late`. Before depending on that flag,
//! include its value in `Inputs` and invalidate on changes within one selection.
use super::*;
use crate::runtime::interface_mixins::SharedRuntimeCache;
use crate::runtime::{GameMixins, LaunchMixinDecisions, RunLoader};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Weak};

/// Chains kept at once. One more is proved every time, as if there were no memo.
const MAX_VERDICTS: usize = 4_096;

/// The classes judged before the state-graph classes, in order (the order decides which
/// handler is the guarded one), and [`HostContext::chain_registers_later`].
pub(super) type Chain = (Vec<String>, bool);

type PackTargets = BTreeMap<String, Vec<(String, bool)>>;

/// What the verdicts in a [`HookMemo`] were proved from, besides their [`Chain`]. An
/// allocation is known by a `Weak`: it keeps the address from being used again and none
/// of the contents alive, and `Arc::make_mut` moves the value away from it.
#[derive(Debug)]
struct Inputs {
    /// The selection, with its graph proofs, plugin verdicts, digests and launch classes.
    selection: Weak<GameMixins>,
    pack_targets: Weak<PackTargets>,
    /// Compared as well as `index`, which stays when empty decisions are first installed
    /// or cleared (`RuntimeMixinState::follow_launch_decisions`).
    decisions: Option<Weak<LaunchMixinDecisions>>,
    index: Weak<SharedRuntimeCache>,
    /// `LinkedClassTable::cache_id` of the runtime's table and of the host's, which
    /// decides whether a linked class takes the place of a modelled one.
    linked: [u64; 2],
    loader: RunLoader,
    own_loader_classes: BTreeSet<String>,
    neoforge: bool,
}

impl Inputs {
    fn of(ctx: &HostContext<'_, '_>) -> Self {
        let runtime = &*ctx.runtime;
        let host = &*runtime.host;
        Self {
            selection: Arc::downgrade(&host.game_mixins),
            pack_targets: Arc::downgrade(&host.pack_mixin_targets),
            decisions: runtime.mixin_index.launch.as_ref().map(Arc::downgrade),
            index: Arc::downgrade(&runtime.mixin_index.cache),
            linked: [runtime.linked.cache_id(), host.linked_classes.cache_id()],
            loader: host.run_loader,
            own_loader_classes: host.own_loader_classes.clone(),
            neoforge: host.is_neoforge_game_classes(),
        }
    }

    fn installed(&self, ctx: &HostContext<'_, '_>) -> bool {
        fn same<T>(known: &Weak<T>, now: &Arc<T>) -> bool {
            std::ptr::eq(known.as_ptr(), Arc::as_ptr(now))
        }
        let runtime = &*ctx.runtime;
        let host = &*runtime.host;
        let Self {
            selection,
            pack_targets,
            decisions,
            index,
            linked,
            loader,
            own_loader_classes,
            neoforge,
        } = self;
        same(selection, &host.game_mixins)
            && same(pack_targets, &host.pack_mixin_targets)
            && match (decisions, &runtime.mixin_index.launch) {
                (Some(known), Some(now)) => same(known, now),
                (None, None) => true,
                _ => false,
            }
            && same(index, &runtime.mixin_index.cache)
            && *linked == [runtime.linked.cache_id(), host.linked_classes.cache_id()]
            && *loader == host.run_loader
            && *own_loader_classes == host.own_loader_classes
            && *neoforge == host.is_neoforge_game_classes()
    }
}

/// See the module docs. One per runtime (`RuntimeMixinState::block_hooks`).
#[derive(Debug, Default)]
pub(crate) struct HookMemo {
    inputs: Option<Inputs>,
    pub(super) verdicts: BTreeMap<Chain, BlockHooks>,
}

impl HookMemo {
    #[cfg(debug_assertions)]
    pub(crate) fn is_empty(&self) -> bool {
        self.inputs.is_none() && self.verdicts.is_empty()
    }

    pub(crate) fn clear(&mut self) {
        if self.inputs.is_some() {
            self.inputs = None;
        }
        if !self.verdicts.is_empty() {
            self.verdicts.clear();
        }
    }
}

impl HostContext<'_, '_> {
    pub(super) fn known_block_hooks(&self, chain: &Chain) -> Option<BlockHooks> {
        let memo = &self.runtime.mixin_index.block_hooks;
        if !memo.inputs.as_ref()?.installed(self) {
            return None;
        }
        memo.verdicts.get(chain).cloned()
    }

    /// Keep a verdict just proved from what is installed now. The verdicts of anything
    /// installed before go.
    pub(super) fn keep_block_hooks(&mut self, chain: Chain, hooks: &BlockHooks) {
        let memo = &self.runtime.mixin_index.block_hooks;
        if !memo.inputs.as_ref().is_some_and(|i| i.installed(self)) {
            let inputs = Some(Inputs::of(self));
            self.runtime.mixin_index.block_hooks = HookMemo {
                inputs,
                verdicts: BTreeMap::new(),
            };
        }
        let verdicts = &mut self.runtime.mixin_index.block_hooks.verdicts;
        if verdicts.len() < MAX_VERDICTS {
            verdicts.insert(chain, hooks.clone());
        }
    }
}

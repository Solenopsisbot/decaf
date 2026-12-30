//! Mods' code inside the game's bootstrap (docs/hotspot/mixin.md, "Mods' code inside the game's
//! bootstrap"): counted, never run.
//!
//! Between the last `preLaunch` entrypoint and the first `main` one the real launch runs the game's
//! own `main` and bootstrap, and with them what Mixins merged into the classes they use. Decaf runs
//! none of it. It cannot run one piece alone either: what that piece reads was left by the game's
//! code and by every other piece before it.
//!
//! So `loader/fabric.rs` lists all of it once Mixin has selected, and each row is counted. From
//! there the state of the mods' statics, of every registry (`StdHost::lose_registry_order`) and of
//! the game folder is not known. The folder's mark waits with the interpreter's
//! (`bootstrap_hold.rs`), at the latest until `preLaunch` ends.
//!
//! A mod that uses the game in `preLaunch` initializes the class there, and what is merged into it
//! runs then. [`State::game_ran_in_pre_launch`] says since when that may be.

use super::{Backend, State};
use crate::runtime::{MixinInjectionPlan, OperandTier};

impl Backend {
    /// Count `plan` on the host, as no use of the game.
    fn count_member(&mut self, plan: &MixinInjectionPlan) {
        let key = self.host().count_bootstrap_callback(plan);
        self.hold.counted_unrun(key);
    }
}

impl State {
    /// Mixin's selection is over, and `members` are what the bootstrap would run. Their file effects
    /// wait with the pass's.
    pub(crate) fn count_bootstrap_members(&mut self, members: &[MixinInjectionPlan]) {
        for member in members {
            self.backend.count_member(member);
            self.backend.host().defer_bootstrap_epoch(member);
        }
    }

    /// The bootstrap starts, and `members` were not known when the selection ended.
    pub(crate) fn count_late_bootstrap_members(&mut self, members: &[MixinInjectionPlan]) {
        for member in members {
            self.backend.count_member(member);
            self.backend
                .session()
                .enter()
                .note_counted_call(&member.callback, OperandTier::Other);
        }
    }

    /// The bootstrap is over: nothing in it adds to a registry that a mod makes from here on.
    pub(crate) fn end_bootstrap(&mut self) {
        self.backend.host().end_registry_order_loss();
    }

    /// Why a game class may be initialized by now, if so.
    pub(crate) fn game_ran_in_pre_launch(&mut self) -> Option<String> {
        self.backend.game_ran()
    }
}

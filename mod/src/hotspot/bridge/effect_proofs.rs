//! w1220 P5 stage 2: counted calls the bridge records itself, under the game file-effect proofs.
//!
//! A routed call to a proven game member already leaves the file epoch when its only count is
//! its own (`Backend::invoke`, `HostContext::call_file_inert_game`). Some counts never reach a
//! route: the block paths refuse an answer on a live block or state and record the member
//! directly (`State::count_block_call`, the live-state refusal in `Backend::dispatch_checked`).
//! A count says Decaf did not answer what the real call answers; whether the real call may touch
//! a file is the proof's question, the same for both. So these sites record through
//! [`Backend::record_counted_member`], which asks the same proof (`game_file_effects::Active`:
//! the member's whole closure, vetoed by every member a Mixin changed and by a late Mixin
//! selection) and otherwise records as before.
use super::{Backend, Fail, MethodRef, native_fail};

impl Backend {
    /// Count `member`; leave the file epoch only when the active proofs permit it.
    pub(super) fn record_counted_member(&mut self, member: &MethodRef) -> Result<(), Fail> {
        let proven = self.game_effects.permits(member);
        let mut context = self.model_context();
        if proven {
            context.record_file_inert_game_call(member)
        } else {
            context.record_unknown_host_call(member)
        }
        .map_err(native_fail)
    }
}

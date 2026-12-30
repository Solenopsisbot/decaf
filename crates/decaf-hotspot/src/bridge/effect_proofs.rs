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
//!
//! The proof reads a member's closure, which loads classes. Real Fabric runs mods' code for every
//! class it loads (Mixin's plugins and extensions, a transformer of a mod's), and that code is in
//! no closure. So the proofs are active only when it can change no file at all
//! ([`Backend::admit_game_effects`]).
use super::bootstrap_hold::application_unproven;
use super::{Backend, Fail, MethodRef, native_fail};
use crate::game_file_effects::Active;
use horizon_native_java::GameMixins;

impl Backend {
    /// Let `active` decide, unless loading a class may change a file. Answers why not. A folder
    /// that code names is a reason as well: it may change there at any later load.
    pub(crate) fn admit_game_effects(&mut self, active: Active) -> Option<String> {
        let why = match self.host().game_mixins() {
            GameMixins::Selected(selection) => {
                let apply = selection.apply_code();
                application_unproven(apply).or_else(|| {
                    let folders: Vec<_> = apply.folders.iter().map(String::as_str).collect();
                    (!folders.is_empty())
                        .then(|| format!("applying Mixins may change {}", folders.join(", ")))
                })
            }
            _ => Some("the selected Mixins are not known".into()),
        };
        self.game_effects = if why.is_none() {
            active
        } else {
            Active::default()
        };
        why
    }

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

#[cfg(test)]
mod tests {
    //! Each assertion fails on its own when its rule is reverted: recording every member through
    //! `record_unknown_host_call` fails the first; recording every member as proven fails the
    //! second and third.
    use super::*;
    use crate::bridge::State;
    use crate::facts::Facts;
    use crate::game_file_effects::{Proofs, selection};
    use horizon_native_java::{PackScan, PluginConfigs, Selection, StdHost};
    use std::sync::Arc;

    const SET_DEFAULT: &str = "net/minecraft/world/level/block/Block#registerDefaultState(Lnet/minecraft/world/level/block/state/BlockState;)V";

    fn member(key: &str) -> MethodRef {
        let (owner, rest) = key.split_once('#').unwrap();
        let at = rest.find('(').unwrap();
        MethodRef {
            owner: owner.into(),
            name: rest[..at].into(),
            descriptor: rest[at..].into(),
        }
    }

    /// `demo/Empty`, a class file with nothing in it.
    fn empty_class() -> Vec<u8> {
        let mut out = b"\xca\xfe\xba\xbe\0\0\0\x3d\0\x05".to_vec();
        for (text, class) in [("demo/Empty", 1), ("java/lang/Object", 3)] {
            out.extend([1, 0, text.len() as u8]);
            out.extend(text.as_bytes());
            out.extend([7, 0, class]);
        }
        out.extend(b"\0\x21\0\x02\0\x04\0\0\0\0\0\0\0\0");
        out
    }

    #[test]
    fn proofs_are_active_only_when_loading_a_class_changes_no_file() {
        let sha = "0".repeat(64);
        let proofs = Proofs::parse(
            format!("game-file-effects-v3\t{sha}\n{SET_DEFAULT}\t{SET_DEFAULT}\n").as_bytes(),
            &sha,
        )
        .unwrap();
        let mut read = Selection::default();
        let mut scan = PackScan::new([]);
        scan.add("demo/Empty.class", &empty_class());
        read.judge_apply_code(&PluginConfigs::default(), &|_| None, &scan);
        for (mixins, admitted) in [
            (GameMixins::Selected(Arc::new(read)), true),
            // The pack's code was not read.
            (GameMixins::Selected(Arc::new(Selection::default())), false),
            (GameMixins::Pending, false),
            (GameMixins::Absent, false),
        ] {
            let mut state = State::try_new(StdHost::new(), Facts::default()).unwrap();
            state.backend.host().install_game_mixins(mixins);
            let active = proofs.activate(&[], selection(), &Default::default());
            assert_eq!(state.backend.admit_game_effects(active).is_none(), admitted);
            state
                .backend
                .record_counted_member(&member(SET_DEFAULT))
                .unwrap();
            assert_eq!(state.backend.model_context().file_epoch().0, !admitted);
        }
    }

    /// Records `key` on a fresh bridge whose proofs hold `SET_DEFAULT` (vetoed by `changed`)
    /// and answers whether the file root is unknown afterwards. The count is always kept.
    fn marks(key: &str, changed: &[&str]) -> bool {
        let sha = "0".repeat(64);
        let proofs = Proofs::parse(
            format!("game-file-effects-v3\t{sha}\n{SET_DEFAULT}\t{SET_DEFAULT}\n").as_bytes(),
            &sha,
        )
        .unwrap();
        let changed: Vec<String> = changed.iter().map(|s| s.to_string()).collect();
        let mut state = State::try_new(StdHost::new(), Facts::default()).unwrap();
        state.backend.game_effects = proofs.activate(&changed, selection(), &Default::default());
        state.backend.record_counted_member(&member(key)).unwrap();
        assert_eq!(state.host().unknown_host_call_count(), 1, "{key}");
        state.backend.model_context().file_epoch().0
    }

    #[test]
    fn a_proven_member_is_counted_without_marking() {
        assert!(
            !marks(SET_DEFAULT, &[]),
            "the proven member leaves the epoch"
        );
        assert!(
            marks(
                "net/minecraft/world/level/block/Block#defaultBlockState()Lnet/minecraft/world/level/block/state/BlockState;",
                &[]
            ),
            "an unproven member marks"
        );
        assert!(
            marks(
                SET_DEFAULT,
                &["net/minecraft/world/level/block/Block#registerDefaultState"]
            ),
            "a Mixin-changed member is vetoed and marks"
        );
    }
}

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
use horizon_native_java::{MixinInjectionPlan, OperandTier};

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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bridge::bootstrap_hold::tests::alone;
    use crate::facts::Facts;
    use horizon_native_java::{Host, MethodRef, StdHost};

    fn member(owner: &str, name: &str, descriptor: &str) -> MethodRef {
        MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        }
    }

    fn counted(handler: &str) -> MixinInjectionPlan {
        MixinInjectionPlan::inject_at_return(
            member("net/minecraft/core/MappedRegistry", "<init>", ""),
            member("demo/mixin/Boot", handler, "()V"),
        )
    }

    fn launch() -> State {
        let mut state = State::new(StdHost::new(), Facts::default());
        state.ensure_models_bound().unwrap();
        state
            .backend
            .model_context()
            .settle_game_mixin_hooks(Some(Vec::new()));
        state.begin_bootstrap_hold();
        state
    }

    fn root_unknown(state: &mut State) -> bool {
        state.backend.session().enter().file_epoch().0
    }

    /// Each member is counted, no registry's order is known from the first on, and the files wait
    /// for the end of `preLaunch`. The count is no use of the game.
    #[test]
    fn what_the_bootstrap_would_run_is_counted_and_marks_the_registries_and_the_files() {
        let _alone = alone();
        let mut state = launch();
        assert!(state.registry_order_known("minecraft:item"));
        state.count_bootstrap_members(&[counted("a"), counted("b")]);
        assert_eq!(state.backend.host().unknown_host_call_count(), 2);
        assert!(!state.registry_order_known("minecraft:item"));
        assert!(!state.registry_walk_known("minecraft:item"));
        assert!(!root_unknown(&mut state), "its mark waits with the pass's");
        assert_eq!(state.game_ran_in_pre_launch(), None);

        // One found when the bootstrap starts marks them at once.
        let mut late = launch();
        late.count_late_bootstrap_members(&[counted("a")]);
        assert_eq!(late.backend.host().unknown_host_call_count(), 1);
        assert!(!late.registry_order_known("minecraft:item"));
        assert!(root_unknown(&mut late));

        // Nothing is counted for nothing.
        let mut none = launch();
        none.count_bootstrap_members(&[]);
        none.count_late_bootstrap_members(&[]);
        none.end_bootstrap();
        assert_eq!(none.backend.host().unknown_host_call_count(), 0);
        assert!(none.registry_order_known("minecraft:item") && !root_unknown(&mut none));
    }

    /// A use of the game shows whatever else was noted first.
    #[test]
    fn a_use_of_the_game_in_pre_launch_shows() {
        let _alone = alone();
        let mut state = launch();
        crate::bridge::bootstrap_hold::real_launch_sign(1, "a look into Knot's loader".into());
        assert!(state.backend.game_use().is_some());
        assert!(
            state
                .game_ran_in_pre_launch()
                .unwrap()
                .contains("Knot's loader")
        );
        // A Mixin into a parent library class ends exact returns immediately.
        let mut lib = launch();
        crate::bridge::bootstrap_hold::real_launch_sign(
            2,
            "Mixins of the library class org/apache/commons/lang3/StringUtils".into(),
        );
        assert!(lib.backend.game_use().is_some());
        assert!(
            lib.game_ran_in_pre_launch()
                .unwrap()
                .contains("StringUtils")
        );
        // A load ends game_ran only when mods have Mixin application code (or register it late).
        let mut quiet_load = launch();
        quiet_load.backend.set_application_code(&[]);
        crate::bridge::bootstrap_hold::real_launch_sign(0, "a load of net/minecraft/A".into());
        assert_eq!(quiet_load.game_ran_in_pre_launch(), None);
        let mut app_load = launch();
        app_load
            .backend
            .set_application_code(&["demo/Plug#postApply()V".into()]);
        crate::bridge::bootstrap_hold::real_launch_sign(0, "a load of net/minecraft/A".into());
        assert!(
            app_load
                .game_ran_in_pre_launch()
                .unwrap()
                .contains("net/minecraft/A")
        );
        let mut late_load = launch();
        late_load.backend.set_application_code(&[]);
        crate::bridge::bootstrap_hold::real_launch_sign(3, "a load of net/minecraft/B".into());
        assert!(
            late_load
                .game_ran_in_pre_launch()
                .unwrap()
                .contains("net/minecraft/B")
        );
        // A routed game call still shows after preLaunch ends, without relying on signs (F3).
        let mut routed = launch();
        routed
            .backend
            .release_bootstrap_effects("the end of preLaunch");
        assert_eq!(routed.game_ran_in_pre_launch(), None);
        routed.backend.note_hooked_member(&member(
            "net/minecraft/server/MinecraftServer",
            "getStatus",
            "()V",
        ));
        assert!(
            routed
                .game_ran_in_pre_launch()
                .unwrap()
                .contains("MinecraftServer#getStatus")
        );
        let mut state = launch();
        crate::bridge::bootstrap_hold::initialized_by_name("net/minecraft/world/Difficulty");
        let why = state.game_ran_in_pre_launch().unwrap();
        assert!(why.contains("net/minecraft/world/Difficulty"), "{why}");

        let mut counts = launch();
        assert_eq!(counts.game_ran_in_pre_launch(), None);
        // Listing a class's members initializes nothing. The file hold still ends there.
        for name in ["getDeclaredField", "getMethods", "getConstructor"] {
            let list = member("java/lang/Class", name, "()V");
            let _ = counts.backend.host().unknown_operand_call(&list);
        }
        assert_eq!(counts.game_ran_in_pre_launch(), None);
        assert!(counts.backend.game_use().is_some());
        let get = member("net/minecraft/core/Registry", "get", "()V");
        let _ = counts.backend.host().unknown_operand_call(&get);
        assert!(
            counts
                .game_ran_in_pre_launch()
                .unwrap()
                .contains("Registry#get")
        );
        // What runs code of the class does, or may.
        for name in ["forName", "newInstance", "getEnumConstants", "getFieldsOf"] {
            let mut runs = launch();
            let call = member("java/lang/Class", name, "()V");
            let _ = runs.backend.host().unknown_operand_call(&call);
            assert!(runs.game_ran_in_pre_launch().is_some(), "{name}");
        }
    }
}

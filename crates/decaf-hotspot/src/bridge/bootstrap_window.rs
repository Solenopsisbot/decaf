//! Mixin callbacks at the end of a game class's static initializer, or of a static bootstrap
//! method, run in the JVM at the time the game runs them (docs/hotspot/mixin.md, "Callbacks inside
//! the game's bootstrap").
//!
//! The game's bootstrap never runs on Decaf, so `loader/fabric.rs` runs such a callback after the
//! last `preLaunch` entrypoint, in the bootstrap's order. That is exact, and not counted, only when
//! nothing can tell it from the game:
//!
//! - **No earlier use of the game.** A mod that uses the game in `preLaunch` can initialize the
//!   target's class there, which runs the callback then. So the first use of the game counts every
//!   callback still to come, before that use is answered ([`Backend::bootstrap_callbacks_overtaken`]).
//! - **No class initialized out of its turn.** A callback can initialize a game class without a
//!   call: an enum constant, `Class.forName`, a subclass of the mod. The bridge sees none of these.
//!   So after every callback the JVM is asked which game classes are initialized. One that the
//!   game initializes later, or that has no known turn ([`placed`]), counts this callback and
//!   every one still to come. That an initializer of a class in its place ran is no news.
//! - **The game half built.** Inside the bootstrap most registries are empty and most classes not
//!   initialized. The models answer for the finished game, so while a callback runs only members
//!   that answer the same at its turn are answered ([`same_at`]). A routed call of any other is
//!   counted, and so is the callback when a native answered one by itself.
//! - **Registrations.** A callback's rows must go into a registry whose earlier rows the game has by
//!   then (`horizon_native_java::bootstrap_registration_exact`).
//!
//! Counting a callback marks the whole game folder unknown at that point, as the interpreter's pass
//! does, and the order and contents of every registry (`StdHost::lose_registry_order`).
//!
//! A callback that is counted before it runs still runs, for what it does to the mods' own state.
//! The game ran it earlier than its turn, in a state nobody knows. So it is watched as one inside
//! the bootstrap is, and each game answer it asks for is counted, except those of [`same_at`]: they
//! are the same earlier too, being made from their arguments, or their registry's rows are unknown
//! already.
//!
//! A callback at the end of `Bootstrap.bootStrap()` that is not counted finds the game built, as
//! the entrypoints after it do, and is answered. Its registrations and what it initializes are
//! watched.
//!
//! Not proven here: that a class Decaf defines from the game's own bytes, whose code crosses no
//! bridge, answers the same inside the bootstrap.

use super::registration_effects::FAST_ROUTE_NOTES_DUE;
use super::{Backend, Fail, State};
use horizon_native_java::{
    MethodRef, MixinInjectionPlan, OperandTier, bootstrap_initialized, bootstrap_reaches,
    bootstrap_registration_exact,
};
use std::collections::BTreeSet;
use std::sync::atomic::Ordering;

/// A callback that will run in the JVM, or ran there with a count.
#[derive(Clone, Debug)]
pub(crate) struct DueCallback {
    pub plan: MixinInjectionPlan,
    pub turn: usize,
    /// It runs inside the bootstrap, not at its end.
    pub inside: bool,
}

#[derive(Default)]
pub(super) struct Window {
    client: bool,
    /// Not run and not counted yet.
    due: Vec<DueCallback>,
    /// Counted before its turn. It runs, and is watched.
    overtaken: Vec<DueCallback>,
    /// The one that runs now.
    open: Option<Open>,
    counted: Vec<CountedCallback>,
    /// The game classes initialized so far that are in their place ([`placed`]).
    initialized: BTreeSet<String>,
}

/// A counted callback, and why it is counted.
#[derive(Clone, Debug)]
pub(crate) struct CountedCallback {
    pub plan: MixinInjectionPlan,
    pub why: String,
}

struct Open {
    callback: DueCallback,
    /// How many registrations there were before it.
    rows: usize,
    /// It was counted before it began.
    overtaken: bool,
    counted: bool,
}

impl Window {
    /// Whether a fast path must still ask before it answers.
    pub(super) fn pending(&self) -> bool {
        !self.due.is_empty() || !self.overtaken.is_empty() || self.open.is_some()
    }

    /// Whether the callback that runs now may not get an answer for the member.
    fn hides(&self, owner: &str, name: &str) -> bool {
        self.open.as_ref().is_some_and(|open| {
            (open.callback.inside || open.overtaken)
                && !same_at(self.client, owner, name, open.callback.turn)
        })
    }
}

/// Game classes the short list of [`same_at`] uses that have no static initializer in 26.3
/// (`javap`), on either side. That the JVM calls one initialized says nothing.
const NO_INITIALIZER: &[&str] = &[
    "net/minecraft/core/DefaultedMappedRegistry",
    "net/minecraft/core/DefaultedRegistry",
    "net/minecraft/core/Holder",
    "net/minecraft/core/Holder$Reference",
    "net/minecraft/core/HolderGetter",
    "net/minecraft/core/HolderLookup",
    "net/minecraft/core/HolderLookup$RegistryLookup",
    "net/minecraft/core/HolderOwner",
    "net/minecraft/core/IdMap",
    "net/minecraft/core/MappedRegistry",
    "net/minecraft/core/Registry",
    "net/minecraft/core/WritableRegistry",
    "net/minecraft/core/component/DataComponentType$Builder",
    "net/minecraft/core/component/DataComponentType$Builder$SimpleType",
    "net/minecraft/network/codec/StreamCodec",
    "net/minecraft/network/codec/StreamDecoder",
    "net/minecraft/network/codec/StreamEncoder",
    "net/minecraft/network/codec/StreamMemberEncoder",
];

/// Whether `owner` is a class Decaf itself defines beside a game class, to run a hook's code from:
/// `<target>$launch$<n>`, `<target>$bootstrap$<n>` or `<target>$bootstrap$<method>$<n>`
/// (`LaunchMain.java`, `BootstrapTail.java`). It has no initializer, and the game has no such class.
fn carrier(owner: &str) -> bool {
    let ends = |rest: &str| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit());
    let hook = |(_, rest): (&str, &str)| ends(rest.rsplit('$').next().unwrap_or(rest));
    owner
        .split_once("$launch$")
        .is_some_and(|(_, rest)| ends(rest))
        || owner.split_once("$bootstrap$").is_some_and(hook)
}

/// Whether the game has initialized `owner` too when `callback` ends. After the end of the
/// bootstrap a class that the bootstrap never reaches is in its place as well: it is initialized by
/// whoever uses it first.
fn placed(client: bool, owner: &str, callback: &DueCallback) -> bool {
    carrier(owner)
        || bootstrap_initialized(client, owner, callback.turn)
        || NO_INITIALIZER.contains(&owner)
        || owner.starts_with("com/mojang/serialization/")
        || matches!(
            owner,
            "net/fabricmc/fabric/api/event/registry/FabricRegistryBuilder"
                | "net/fabricmc/fabric/api/event/registry/RegistryAttribute"
        )
        || !callback.inside && !bootstrap_reaches(client, owner)
}

/// Whether a member of `owner` answers inside the bootstrap, at `turn`, as it does in the finished
/// game, and using it there initializes nothing early.
///
/// The list is short on purpose. What is not on it is counted:
///
/// - the JDK, Fabric Loader and the DataFixerUpper codecs, which hold no game state;
/// - `Identifier` and `ResourceKey`: values made from their arguments;
/// - a data component type's builder;
/// - the static fields of `BuiltInRegistries`, which are its registries, not what they hold;
/// - `Registry.register`. Its rows are checked when the callback ends;
/// - Fabric API's registry builder, which adds a new registry to the full root.
fn same_at(client: bool, owner: &str, name: &str, turn: usize) -> bool {
    const REGISTRIES: &str = "net/minecraft/core/registries/BuiltInRegistries";
    let ended = |class: &str| bootstrap_initialized(client, class, turn);
    match owner {
        "net/minecraft/resources/Identifier" | "net/minecraft/resources/ResourceKey" => {
            ended(owner)
        }
        "net/minecraft/core/component/DataComponentType" => name == "builder" && ended(owner),
        "net/minecraft/core/component/DataComponentType$Builder" => {
            matches!(
                name,
                "persistent"
                    | "networkSynchronized"
                    | "cacheEncoding"
                    | "ignoreSwapAnimation"
                    | "build"
            ) && ended("net/minecraft/core/component/DataComponentType")
        }
        REGISTRIES => {
            ended(owner)
                && !name.is_empty()
                && name.bytes().all(|b| b.is_ascii_uppercase() || b == b'_')
        }
        "net/minecraft/core/Registry" => name == "register" && ended(REGISTRIES),
        "net/fabricmc/fabric/api/event/registry/FabricRegistryBuilder" => {
            matches!(name, "create" | "attribute" | "buildAndRegister") && ended(REGISTRIES)
        }
        "net/fabricmc/fabric/api/event/registry/RegistryAttribute" => true,
        _ => {
            owner.starts_with("com/mojang/serialization/")
                || !super::bootstrap_hold::game_owner(owner)
        }
    }
}

impl Backend {
    /// Count `plan`, which does not run at the game's own time, and mark the game folder.
    fn count_callback(&mut self, plan: &MixinInjectionPlan, why: &str) {
        self.window.counted.push(CountedCallback {
            plan: plan.clone(),
            why: why.to_owned(),
        });
        let Some(session) = self.session.as_mut() else {
            return;
        };
        let key = session.host_mut().count_bootstrap_callback(plan);
        session
            .enter()
            .note_counted_call(&plan.callback, OperandTier::Other);
        // The count itself uses nothing. What the callback did is asked for by itself.
        self.hold.counted_by_pass(key);
    }

    /// The game was used out of the bootstrap's order: count every callback still to come (module
    /// docs).
    pub(super) fn bootstrap_callbacks_overtaken(&mut self, why: &str) {
        for callback in std::mem::take(&mut self.window.due) {
            self.count_callback(&callback.plan, why);
            self.window.overtaken.push(callback);
        }
    }

    /// After `callback` ran: the first use of the game that is not in its place, if any.
    fn misplaced_use(&mut self, callback: &DueCallback) -> Option<String> {
        let client = self.window.client;
        let mut initialized = std::mem::take(&mut self.window.initialized);
        let used = self.game_use_but(&mut |owner| {
            let known = initialized.contains(owner) || placed(client, owner, callback);
            if known {
                initialized.insert(owner.to_owned());
            }
            known
        });
        self.window.initialized = initialized;
        used
    }

    /// Before a member of the game or of a mod's shimmed library is answered, on any path.
    pub(super) fn use_in_window(&mut self, owner: &str, name: &str) {
        if self.window.hides(owner, name) {
            if let Some(open) = &mut self.window.open
                && !std::mem::replace(&mut open.counted, true)
            {
                let plan = open.callback.plan.clone();
                self.count_callback(&plan, &format!("it used {owner}#{name}"));
            }
        } else if self.window.open.is_none()
            && !self.window.due.is_empty()
            && super::bootstrap_hold::game_owner(owner)
        {
            self.bootstrap_callbacks_overtaken(&format!("{owner}#{name} was used before it"));
        }
    }
}

impl State {
    /// After a routed member's notes, before any answer: a member the open callback may not see is
    /// counted and answers nothing.
    pub(super) fn enter_window(&mut self, member: &MethodRef) -> Result<(), Fail> {
        if self.backend.window.hides(&member.owner, &member.name) {
            return self.count_entity_call(member);
        }
        Ok(())
    }

    /// [`Self::enter_window`] for a fast path, which counts nothing: the call takes its route.
    pub(super) fn fast_in_window(&self, member: &MethodRef) -> Result<(), Fail> {
        if self.backend.window.hides(&member.owner, &member.name) {
            return Err(Fail::Refuse("not inside the game's bootstrap".into()));
        }
        Ok(())
    }

    /// Mixin's selection is over. `left` do not run: they are counted now, and their file effects
    /// wait with the pass's (`bootstrap_hold.rs`). `due` run in the JVM.
    pub(crate) fn settle_bootstrap_callbacks(
        &mut self,
        client: bool,
        left: Vec<(MixinInjectionPlan, String)>,
        due: Vec<DueCallback>,
    ) {
        for (plan, why) in left {
            let key = self.backend.host().count_bootstrap_callback(&plan);
            self.backend.host().defer_bootstrap_epoch(&plan);
            self.backend.hold.counted_by_pass(key);
            self.backend
                .window
                .counted
                .push(CountedCallback { plan, why });
        }
        self.backend.window.client = client;
        self.backend.window.due = due;
        FAST_ROUTE_NOTES_DUE.store(true, Ordering::Release);
    }

    /// The bootstrap starts: a use of the game that crossed no bridge counts too.
    pub(crate) fn begin_bootstrap_callbacks(&mut self) {
        if !self.backend.window.due.is_empty()
            && let Some(why) = self.backend.game_use_but(&mut carrier)
        {
            self.backend
                .bootstrap_callbacks_overtaken(&format!("{why} came before it"));
        }
    }

    /// `plan` cannot run after all: count it, unless it is counted already.
    pub(crate) fn drop_bootstrap_callback(&mut self, plan: &MixinInjectionPlan, why: &str) {
        if let Some((_, false)) = self.take_callback(plan) {
            self.backend.count_callback(plan, why);
        }
    }

    /// The bootstrap is over, or the launch never got there: what still waits does not run.
    pub(crate) fn end_bootstrap_callbacks(&mut self, why: &str) {
        self.backend.bootstrap_callbacks_overtaken(why);
        self.backend.window.overtaken.clear();
        self.backend.host().end_registry_order_loss();
    }

    /// `callback` was selected, by Mixin's own account, and the plan never named it: count it.
    pub(crate) fn count_unplanned_callback(&mut self, plan: &MixinInjectionPlan, why: &str) {
        self.backend.count_callback(plan, why);
    }

    /// Take `plan` from what still waits, and whether it is counted already.
    fn take_callback(&mut self, plan: &MixinInjectionPlan) -> Option<(DueCallback, bool)> {
        let window = &mut self.backend.window;
        [(&mut window.due, false), (&mut window.overtaken, true)]
            .into_iter()
            .find_map(|(waiting, counted)| {
                let at = waiting.iter().position(|row| row.plan == *plan)?;
                Some((waiting.remove(at), counted))
            })
    }

    /// `plan` runs next, watched.
    pub(crate) fn open_bootstrap_callback(&mut self, plan: &MixinInjectionPlan) {
        if let Some((callback, counted)) = self.take_callback(plan) {
            let rows = self.backend.host().registrations().len();
            self.backend.window.open = Some(Open {
                callback,
                rows,
                overtaken: counted,
                counted,
            });
            FAST_ROUTE_NOTES_DUE.store(true, Ordering::Release);
        }
    }

    /// The callback that ran is over; `failed`: it threw or was refused.
    pub(crate) fn close_bootstrap_callback(&mut self, failed: bool) {
        let Some(open) = self.backend.window.open.take() else {
            return;
        };
        // Once the game is built, its order matters to the callbacks still to come alone.
        let ordered = open.callback.inside || !self.backend.window.due.is_empty();
        let used = ordered
            .then(|| self.backend.misplaced_use(&open.callback))
            .flatten();
        let callback = open.callback;
        let client = self.backend.window.client;
        let misplaced = self
            .backend
            .host()
            .registrations()
            .iter()
            .skip(open.rows)
            .find(|row| !bootstrap_registration_exact(client, &row.registry, callback.turn))
            .map(|row| format!("it registered into {}", row.registry));
        let why = misplaced
            .or_else(|| failed.then(|| "it failed".to_owned()))
            .or_else(|| used.as_ref().map(|used| format!("{used} out of its turn")));
        if let Some(why) = why
            && !open.counted
        {
            self.backend.count_callback(&callback.plan, &why);
        }
        if let Some(used) = used {
            self.backend
                .bootstrap_callbacks_overtaken(&format!("{used} came before it"));
        }
    }

    /// Every callback counted so far, for the report.
    pub(crate) fn counted_bootstrap_callbacks(&self) -> &[CountedCallback] {
        &self.backend.window.counted
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bridge::bootstrap_hold::tests::alone;
    use crate::bridge::{RouteKind, RouteSpec};
    use crate::facts::Facts;
    use horizon_native_java::{Host, StdHost};

    const COMPONENTS: &str = "net/minecraft/core/component/DataComponents";
    const REGISTRIES: &str = "net/minecraft/core/registries/BuiltInRegistries";
    const REGISTRY: &str = "net/minecraft/core/Registry";
    const KEY: &str = "net/minecraft/resources/ResourceKey";
    /// `ResourceKey#create`, `Registry#getValue`: the first answers the same everywhere.
    const SAME: i32 = 0;
    const OTHER: i32 = 1;

    fn member(owner: &str, name: &str, descriptor: &str) -> MethodRef {
        MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        }
    }

    fn callback(handler: &str) -> MixinInjectionPlan {
        MixinInjectionPlan::inject_at_return(
            member(COMPONENTS, "<clinit>", ""),
            member("demo/mixin/Boot", handler, "()V"),
        )
    }

    /// A launch past its selection, with `due` still to run at the end of `DataComponents`'
    /// initializer, or of the bootstrap.
    fn launch(due: &[&str], inside: bool) -> State {
        let object = "Ljava/lang/Object;";
        let mut state = State::new(StdHost::new(), Facts::default())
            .with_routes(
                [(KEY, "create"), (REGISTRY, "getValue")].map(|(owner, name)| RouteSpec {
                    kind: RouteKind::Static,
                    member: member(owner, name, &format!("({object}){object}")),
                }),
            )
            .unwrap();
        state.ensure_models_bound().unwrap();
        // No selected Mixin changes the game, so an answer marks nothing by itself.
        state
            .backend
            .model_context()
            .settle_game_mixin_hooks(Some(Vec::new()));
        state.begin_bootstrap_hold();
        let turn = (0..5000)
            .find(|&turn| bootstrap_initialized(false, COMPONENTS, turn))
            .unwrap();
        let due = due.iter().map(|handler| DueCallback {
            plan: callback(handler),
            turn,
            inside,
        });
        state.settle_bootstrap_callbacks(false, Vec::new(), due.collect());
        state
    }

    fn counts(state: &mut State) -> usize {
        state.backend.host().unknown_host_call_count()
    }

    fn root_unknown(state: &mut State) -> bool {
        state.backend.session().enter().file_epoch().0
    }

    fn whys(state: &State) -> Vec<&str> {
        let counted = state.counted_bootstrap_callbacks().iter();
        counted.map(|row| row.why.as_str()).collect()
    }

    /// Inside the bootstrap a member of the finished game is counted on every entry, and so is the
    /// callback, once. One that answers the same there is answered, and counts nothing.
    #[test]
    fn a_callback_gets_only_what_the_half_built_game_answers_the_same() {
        let _alone = alone();
        let mut same = launch(&["same"], true);
        same.open_bootstrap_callback(&callback("same"));
        same.enter_boxed_route(SAME, None).unwrap();
        same.enter_object_lane(SAME).unwrap();
        same.note_fast_route_entry(SAME).unwrap();
        same.close_bootstrap_callback(false);
        assert_eq!((counts(&mut same), root_unknown(&mut same)), (0, false));

        type Enter = fn(&mut State) -> bool;
        let entries: [(&str, Enter); 3] = [
            ("boxed", |s| {
                matches!(s.enter_boxed_route(OTHER, None), Err(Fail::Counted))
            }),
            ("object", |s| {
                matches!(s.enter_object_lane(OTHER), Err(Fail::Counted))
            }),
            ("scalar", |s| {
                let answer = super::super::lanes::invoke(s, None, OTHER, 0, [0]);
                matches!(answer, Err(Fail::Counted))
            }),
        ];
        for (what, enter) in entries {
            let mut state = launch(&["reads"], true);
            state.open_bootstrap_callback(&callback("reads"));
            assert!(state.note_fast_route_entry(OTHER).is_err(), "{what}");
            assert_eq!(counts(&mut state), 0, "{what}: the route counts it");
            assert!(enter(&mut state), "{what}");
            assert!(enter(&mut state), "{what}: again");
            assert!(root_unknown(&mut state), "{what}");
            state.close_bootstrap_callback(true);
            // Two calls and the callback.
            assert_eq!(counts(&mut state), 3, "{what}");
            assert_eq!(
                whys(&state),
                ["it used net/minecraft/core/Registry#getValue"],
                "{what}"
            );
        }

        // The end of the bootstrap has the finished game.
        let mut end = launch(&["end"], false);
        end.open_bootstrap_callback(&callback("end"));
        end.enter_boxed_route(OTHER, None).unwrap();
        end.close_bootstrap_callback(false);
        assert_eq!(counts(&mut end), 0);
    }

    /// The first use of the game counts what has not run, before it is answered. The JDK and the
    /// loader are none, and a counted callback is no use of the game itself. What is counted still
    /// runs, and is watched: the game ran it earlier, before it had what the models answer from.
    #[test]
    fn a_use_of_the_game_before_the_bootstrap_counts_what_is_due() {
        let _alone = alone();
        let mut idle = launch(&["a", "b"], true);
        idle.backend
            .use_game("net/fabricmc/loader/api/FabricLoader", "getInstance");
        idle.backend.use_game("java/util/List", "size");
        idle.begin_bootstrap_callbacks();
        assert_eq!(counts(&mut idle), 0);
        idle.enter_boxed_route(SAME, None).unwrap();
        assert_eq!(counts(&mut idle), 2);
        assert!(root_unknown(&mut idle));
        assert!(whys(&idle)[0].ends_with("ResourceKey#create was used before it"));
        // They still run, and are not counted again. Each game answer inside one is.
        idle.open_bootstrap_callback(&callback("a"));
        idle.enter_boxed_route(SAME, None).unwrap();
        assert_eq!(counts(&mut idle), 2);
        assert!(idle.note_fast_route_entry(OTHER).is_err());
        assert!(matches!(
            idle.enter_boxed_route(OTHER, None),
            Err(Fail::Counted)
        ));
        idle.close_bootstrap_callback(true);
        assert_eq!((counts(&mut idle), whys(&idle).len()), (3, 2));
        // The next one is watched too, and nothing is after the last.
        idle.open_bootstrap_callback(&callback("b"));
        assert!(matches!(idle.enter_object_lane(OTHER), Err(Fail::Counted)));
        idle.close_bootstrap_callback(false);
        idle.enter_boxed_route(OTHER, None).unwrap();
        assert_eq!((counts(&mut idle), whys(&idle).len()), (4, 2));

        // One at the end of the bootstrap is watched as well once it is counted.
        let mut end = launch(&["end"], false);
        end.enter_boxed_route(SAME, None).unwrap();
        end.open_bootstrap_callback(&callback("end"));
        assert!(matches!(
            end.enter_boxed_route(OTHER, None),
            Err(Fail::Counted)
        ));
        end.close_bootstrap_callback(false);

        // A use that crossed no bridge shows when the bootstrap starts.
        let mut counted = launch(&["a"], true);
        counted
            .backend
            .host()
            .unknown_operand_call(&member(REGISTRY, "get", "()V"))
            .unwrap();
        counted.begin_bootstrap_callbacks();
        assert_eq!(counts(&mut counted), 2);

        let mut left = launch(&[], true);
        left.settle_bootstrap_callbacks(
            false,
            vec![(callback("left"), "it is not at TAIL alone".into())],
            vec![DueCallback {
                plan: callback("due"),
                turn: 1,
                inside: true,
            }],
        );
        assert!(!root_unknown(&mut left), "its mark waits with the pass's");
        left.begin_bootstrap_callbacks();
        assert_eq!(counts(&mut left), 1);
        left.drop_bootstrap_callback(&callback("due"), "no more");
        left.drop_bootstrap_callback(&callback("due"), "no more");
        assert_eq!(counts(&mut left), 2);
        assert!(root_unknown(&mut left));
    }

    /// A counted call inside a callback may have initialized what a later one is in: that one is
    /// counted, before it runs.
    #[test]
    fn a_use_inside_a_callback_counts_the_ones_after_it() {
        let _alone = alone();
        let mut state = launch(&["reads", "later"], true);
        state.open_bootstrap_callback(&callback("reads"));
        assert!(state.enter_boxed_route(OTHER, None).is_err());
        assert_eq!(whys(&state).len(), 1);
        state.close_bootstrap_callback(false);
        assert_eq!(whys(&state).len(), 2);
        assert!(whys(&state)[1].ends_with("came before it"));

        // An answer that is the same there leaves the later one alone.
        let mut state = launch(&["same", "later"], true);
        state.open_bootstrap_callback(&callback("same"));
        state.enter_boxed_route(SAME, None).unwrap();
        state.close_bootstrap_callback(false);
        assert_eq!((counts(&mut state), root_unknown(&mut state)), (0, false));

        // A failure is no use of the game by itself: the count of one is not taken for one.
        let mut state = launch(&["fails", "later"], true);
        state.open_bootstrap_callback(&callback("fails"));
        state.close_bootstrap_callback(true);
        assert_eq!(whys(&state), ["it failed"]);
    }

    /// What never ran is counted once, and no order of a registry is known after any count.
    #[test]
    fn what_the_launch_never_reached_is_counted() {
        let _alone = alone();
        let mut state = launch(&["a", "b"], true);
        assert!(state.registry_order_known("minecraft:item"));
        assert!(state.registry_walk_known("minecraft:item"));
        state.enter_boxed_route(SAME, None).unwrap();
        assert!(!state.registry_order_known("minecraft:item"));
        assert!(!state.registry_walk_known("minecraft:item"));
        state.end_bootstrap_callbacks("the bootstrap was not reached");
        assert_eq!(counts(&mut state), 2);
        // None is left to open.
        state.open_bootstrap_callback(&callback("a"));
        state.enter_boxed_route(OTHER, None).unwrap();

        let mut state = launch(&["a"], true);
        state.end_bootstrap_callbacks("the bootstrap was not reached");
        assert_eq!(whys(&state), ["the bootstrap was not reached"]);
    }

    /// A class is in its place when the game has initialized it by the callback's turn, or when it
    /// has no initializer. After the end so is one the bootstrap never reaches.
    #[test]
    fn a_class_is_in_its_place_by_the_games_own_order() {
        let _alone = alone();
        const ITEMS: &str = "net/minecraft/world/item/Items";
        let turn = (0..5000)
            .find(|&turn| bootstrap_initialized(false, COMPONENTS, turn))
            .unwrap();
        let mut at = DueCallback {
            plan: callback("a"),
            turn,
            inside: true,
        };
        assert!(placed(false, COMPONENTS, &at));
        assert!(placed(false, REGISTRY, &at));
        assert!(!placed(false, ITEMS, &at));
        assert!(!placed(false, "net/minecraft/never/Reached", &at));
        // The class a hook's code runs from is Decaf's own.
        for (class, own) in [
            ("net/minecraft/server/Main$launch$0", true),
            ("net/minecraft/server/Bootstrap$bootstrap$1", true),
            (
                "net/minecraft/core/component/DataComponents$bootstrap$clinit$12",
                true,
            ),
            ("net/minecraft/world/item/Items$bootstrap$clinit$x", false),
            ("net/minecraft/world/item/Items$launch$", false),
            ("net/minecraft/world/item/Items$1", false),
        ] {
            assert_eq!(placed(false, class, &at), own, "{class}");
        }
        at.inside = false;
        assert!(!placed(false, ITEMS, &at));
        assert!(placed(false, "net/minecraft/never/Reached", &at));
        for class in NO_INITIALIZER {
            assert!(!bootstrap_reaches(false, class), "{class}");
            assert!(!bootstrap_reaches(true, class), "{class}");
        }
    }

    /// A callback that fails is counted.
    #[test]
    fn a_failed_callback_is_counted() {
        let _alone = alone();
        let mut state = launch(&["fails"], true);
        state.open_bootstrap_callback(&callback("fails"));
        state.close_bootstrap_callback(true);
        assert_eq!((counts(&mut state), whys(&state)), (1, vec!["it failed"]));
        assert!(root_unknown(&mut state));
    }

    /// The members of the short list need their class initialized at the callback's turn.
    #[test]
    fn a_member_answers_the_same_only_after_its_class() {
        let _alone = alone();
        let ended = |class: &str| (0..5000).find(|&at| bootstrap_initialized(false, class, at));
        let registries = ended(REGISTRIES).unwrap();
        for (owner, name) in [
            (REGISTRIES, "DATA_COMPONENT_TYPE"),
            (REGISTRY, "register"),
            (
                "net/fabricmc/fabric/api/event/registry/FabricRegistryBuilder",
                "buildAndRegister",
            ),
        ] {
            assert!(same_at(false, owner, name, registries), "{owner}#{name}");
            assert!(
                !same_at(false, owner, name, registries - 1),
                "{owner}#{name}"
            );
        }
        for (owner, name) in [
            (REGISTRIES, "bootStrap"),
            (REGISTRY, "getValue"),
            ("net/minecraft/world/level/block/Blocks", "STONE"),
            ("net/fabricmc/fabric/api/event/Event", "register"),
        ] {
            assert!(!same_at(false, owner, name, 5000), "{owner}#{name}");
        }
        assert!(same_at(false, "java/util/List", "size", 0));
    }
}

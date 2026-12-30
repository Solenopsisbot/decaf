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
//!   then (`crate::runtime::bootstrap_registration_exact`).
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
use crate::runtime::{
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

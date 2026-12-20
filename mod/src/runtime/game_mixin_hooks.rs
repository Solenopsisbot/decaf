//! w1220 P5 review (P1-1, P1-3, P2-1): host answers that skipped code real Fabric runs.
//!
//! docs/hotspot/sandbox.md, "Counted game methods": any selected Mixin that can edit a member
//! invalidates a proof about it, including game Mixins left to H5a, and an unresolved target
//! invalidates every proof. A host answer is such a proof: the host answers a game member from
//! its model and never runs the Mixin handlers real Fabric weaves into it. So, on a host that
//! enforces it ([`StdHost::enforce_game_mixin_hooks`], the HotSpot embedder's), the answer for
//! a member a selected game-target Mixin may edit sets the file epoch, with the member as its
//! cause and nothing counted. An answer that counted is left to the counted rule, whose proofs
//! veto on the same Mixin changes (decaf-hotspot's game-file effects, and
//! `Host::declaration_omissions_only` below). The same set decides whether the registration path is
//! Mixin-free, which the registration-effects verdicts need (`fabric_registry.rs`,
//! "Registration effects").
//!
//! What "may edit" means here is deliberately coarse, because nothing at run time knows the
//! closure of a host-answered member: the host's answer for `Registry.register` stands for
//! `MappedRegistry.register`, `ResourceKey.create`, `Holder$Reference.bindValue` and whatever
//! they call, and a Mixin on any of those runs inside it. So the settled set
//! ([`GameMixinHooks`]) is the game classes any selected Mixin targets: the changes the
//! embedder settled (`HostContext::settle_selected_mixins`: decaf-hotspot's `gameFileChanges`,
//! every target of every selected Mixin, by class or member, plus the class tweaks), joined
//! with the runtime's own selection over the vanilla table
//! ([`Runtime::selected_mixins_targeting`], which includes linked Mixins and those Decaf cannot
//! run). If that set has any game class, every host answer for a game member is hooked and no
//! registration path is Mixin-free. Until the changes are settled, or when they are `?` or
//! `""`, the same holds. Only a launch whose selection targets no game class at all keeps its
//! host answers and registration verdicts; narrowing that needs closures over the server jar
//! (P5 stage 2), not a hierarchy guess.
//!
//! P5 stage 2 (a) narrows that in the re-check's order (w1220-p5-recheck.md, Item 3), one sound
//! step at a time. Step 1: a read of an existing object's field (`getfield`, the bridge's
//! instance-field routes) is never hooked. The receiver exists, so its class is initialized,
//! and Mixin weaves no code into a field read; code that redirects an access lives in the
//! reading method, which is mod code that really runs. Static reads, calls and `new` stay
//! coarse: a static read can still run a changed `<clinit>`, and a call runs its member's
//! closure, which only the stage-2 analyzer can bound.
//!
//! P1-1 is the other half: a bootstrap callback the pass counts instead of running, or a
//! host-answered top-level frame that counted, ran nothing real Fabric ran. Those set the
//! epoch too ([`StdHost::set_file_epoch`], `invoke_persistent`). Real Fabric runs that code in
//! `Bootstrap.bootStrap()`, after Knot's Mixin selection and before the first entrypoint, while
//! Decaf's pass runs before the embedder's selection; so the HotSpot embedder holds the epoch
//! the pass set across its selection ([`StdHost::defer_file_epoch_past_selection`]) and sets it
//! again, cause and all, as soon as selection is done
//! (`HostContext::apply_deferred_file_epoch`). The mark moves to where real Fabric makes it;
//! it is never dropped. The pass's registrations wait the same way: their listener verdicts
//! (P1-2) are given once selection is done, not at the first answer selection asks for.
use crate::runtime::interface_mixins::vanilla_class_names;
use crate::runtime::io_epoch::{ladder, trace_epoch};
use crate::runtime::{Host, MethodRef, NativeError, OperandTier, Runtime, StdHost, Value};
use std::collections::BTreeSet;

/// What the selected Mixins hook (module docs).
#[derive(Debug, Clone, Default)]
pub(crate) enum GameMixinHooks {
    /// Not settled, `?` or `""`: every game member.
    #[default]
    Unknown,
    /// The game classes some selected Mixin targets; any one hooks every game member. Read at
    /// the given selection generation (`clinit_hooks::generation`): a late reselection makes it
    /// stale, and a stale one hooks every game member (F1 review P2-3: the same revocation as
    /// the codec gate's).
    Known(BTreeSet<String>, u64),
}

/// Whether `owner` names a game class: the server jar's packages.
fn game_class(owner: &str) -> bool {
    owner.starts_with("net/minecraft/") || owner.starts_with("com/mojang/")
}

impl GameMixinHooks {
    /// A selection read now.
    pub(crate) fn known(targets: BTreeSet<String>) -> Self {
        Self::Known(targets, crate::runtime::clinit_hooks::generation())
    }

    /// Whether some selected Mixin may run inside a host-answered game member.
    fn any(&self) -> bool {
        match self {
            Self::Unknown => true,
            Self::Known(targets, generation) => {
                !targets.is_empty() || *generation != crate::runtime::clinit_hooks::generation()
            }
        }
    }
}

impl StdHost {
    /// From now on, a host answer for a game member a selected Mixin may hook sets the file
    /// epoch, and the registration-effects verdicts need a Mixin-free path (module docs).
    /// decaf-hotspot's bridge turns this on with [`Self::enforce_registration_effects`].
    pub fn enforce_game_mixin_hooks(&mut self) {
        self.game_mixin_hooks_enforced = true;
    }

    /// Whether a host answer for a member of `owner` must set the file epoch: enforced, a game
    /// class, and hooked (module docs). [`Host::game_mixin_hooked`] for this host.
    pub(crate) fn mixin_hooked_owner(&self, owner: &str) -> bool {
        self.game_mixin_hooks_enforced && game_class(owner) && self.game_mixin_hooks.any()
    }

    /// Whether no selected Mixin can run inside a registration (the registration verdicts'
    /// condition): the settled set has no game class (module docs).
    pub(crate) fn game_mixin_free(&self) -> bool {
        !self.game_mixin_hooks.any()
    }

    /// P1-1: set the file epoch on the host's own files, for code it counted outside any
    /// runtime (a bootstrap callback counted instead of run): the mark at `/` that
    /// `Runtime::io_set_epoch` sets, with the same ladder note, trace and cause.
    pub fn set_file_epoch(&mut self, cause: &MethodRef, tier: OperandTier) {
        let already = self.io_file_unknown("/");
        ladder::note_attempt(cause, tier, already);
        if !already {
            trace_epoch(cause, tier);
            self.observe_file_epoch(cause, tier);
        }
        self.io_paths
            .insert("?unknown-path:/".to_owned(), "/".to_owned());
    }
}

impl StdHost {
    /// P1-1, the HotSpot embedder's order (module docs): right after the bootstrap pass,
    /// before the config plugins and Mixin selection run, hold the file epoch the pass set
    /// (`root_unknown_before`: whether the root was already unknown before the pass, in which
    /// case nothing moves). The mark at `/` and its cause leave the files and wait in
    /// [`Self::deferred_file_epoch`] until `HostContext::apply_deferred_file_epoch` sets them
    /// again. Answers whether an epoch was held.
    pub fn defer_file_epoch_past_selection(&mut self, root_unknown_before: bool) -> bool {
        const ROOT: &str = "?unknown-path:/";
        // The registrations recorded so far wait too (`unproven_registration_effects`).
        self.awaiting_selection = true;
        if root_unknown_before
            || self.deferred_file_epoch.is_some()
            || !self.io_paths.contains_key(ROOT)
            || self.io_paths.contains_key("?unknown-file:/")
        {
            return false;
        }
        self.io_paths.remove(ROOT);
        let cause = self.io_epoch_cause.take().map_or_else(
            || {
                (
                    MethodRef {
                        owner: "net/minecraft/server/Bootstrap".into(),
                        name: "bootStrap".into(),
                        descriptor: "()V".into(),
                    },
                    OperandTier::Other,
                )
            },
            |cause| (*cause).clone(),
        );
        self.deferred_file_epoch = Some(cause);
        true
    }

    /// The epoch [`Self::defer_file_epoch_past_selection`] holds, if any.
    pub fn deferred_file_epoch(&self) -> Option<&(MethodRef, OperandTier)> {
        self.deferred_file_epoch.as_ref()
    }
}

impl Runtime<'_, StdHost> {
    /// P1-1: set the epoch [`StdHost::defer_file_epoch_past_selection`] held, with its cause
    /// (`HostContext::apply_deferred_file_epoch`).
    pub(crate) fn apply_deferred_file_epoch(&mut self) {
        self.host.awaiting_selection = false;
        if let Some((cause, tier)) = self.host.deferred_file_epoch.take() {
            self.io_set_epoch(&cause, tier);
        }
    }
}

impl<H: Host> Runtime<'_, H> {
    /// [`Host::game_mixin_hooked`] for an answer the host gave for `r`: sets the file epoch
    /// with `r` as its cause, once (a later hooked answer finds the root already unknown and
    /// adds no ladder attempt).
    pub(crate) fn note_game_mixin_hooked_answer(&mut self, r: &MethodRef) {
        if self.host.game_mixin_hooked(&r.owner) && !self.io_file_unknown("/") {
            self.io_set_epoch(r, OperandTier::Other);
        }
    }

    /// w1220 P5 re-check (R-P1-2): `self.host.invoke(r, args)` for a host answer that does not
    /// go through `finish_host_call` (a static `@Invoker` whose target the host answers, a
    /// method reference to a host-answered static), with the same hooked-answer note: one that
    /// counted nothing sets the epoch when `r` may be hooked.
    pub(crate) fn host_invoke_noting_hooks(
        &mut self,
        r: &MethodRef,
        args: &[Value],
    ) -> Result<Value, NativeError> {
        let before = self.host.counted_unknown_calls();
        let value = self.host.invoke(r, args)?;
        if self.host.counted_unknown_calls() == before {
            self.note_game_mixin_hooked_answer(r);
        }
        Ok(value)
    }

    /// w1220 P5 re-check 2 (R1-P1-1): [`Self::host_invoke_noting_hooks`] for a host instance
    /// call outside `finish_host_call`: a constructor reference to a class outside the jar
    /// (`GameClass::new`), which runs the host's `<init>` on a fresh object.
    pub(crate) fn host_invoke_instance_noting_hooks(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        args: &[Value],
    ) -> Result<Value, NativeError> {
        let before = self.host.counted_unknown_calls();
        let value = self.host.invoke_instance(r, receiver, args)?;
        if self.host.counted_unknown_calls() == before {
            self.note_game_mixin_hooked_answer(r);
        }
        Ok(value)
    }
}

/// A game class to ask [`Host::game_mixin_hooked`] about when the call itself names none.
/// While the rule is per launch (module docs: any game target hooks every game member), a host
/// hooks this class exactly when it hooks every game class.
const ANY_GAME_CLASS: &str = "net/minecraft/";

/// w1220 P5 audit: the answers the runtime gives itself, outside any jar body and before (or
/// instead of) the host call `finish_host_call` notes. `invoke_method_instruction`'s ~90
/// model arms (`recipe_serializer::runtime_call`, `dfu_*`, `text::runtime_call`, the screen,
/// enum, `Optionull` and server-facade models, reflection, ...) and the outside-target arms of
/// a method reference (`invoke_callback`) answer game members the same way the host does: from
/// a model, without the Mixin handlers real Fabric weaves into them. Rather than one note per
/// arm, each path notes once where its arms converge, with the counted rule `finish_host_call`
/// uses (an answer that counted is the counted rule's).
///
/// What makes an answer a game member's: the call names a game class, or one of its operands
/// (receiver or argument) is a game value ([`Runtime::game_class_of`]). The second test is the
/// one a JDK call site needs: `Object#toString` on a game object, `HashMap#put` with a game key
/// (its `hashCode` and `equals`), `Class#getMethod` on a game class. While the rule is per
/// launch, every game object a model can hold came through a noting point first: a host answer
/// (`finish_host_call`), a game call site (here), a static read (`host_static_field`), a
/// firing (decaf-hotspot's `State::note_firing_hooks`) or a bridge route (`enter_boxed_route`,
/// `enter_object_lane`). A field read of such an object is no hooked answer (module docs). The
/// one game value that comes through none is a `Class` constant (`ldc`), which reflection
/// turns into game members. The operand test makes the argument unnecessary: it marks every one
/// of these cases where it is used.
impl<H: Host> Runtime<'_, H> {
    /// The noting point for an answer the runtime gave for `r` with `operands` (the receiver
    /// and arguments), when `before` was [`Host::counted_unknown_calls`] as the call began:
    /// an answer that counted nothing for a game member sets the file epoch (module docs).
    pub(crate) fn note_outside_answer<'v>(
        &mut self,
        r: &MethodRef,
        operands: impl IntoIterator<Item = &'v Value>,
        before: usize,
    ) {
        // The cheap tests first: a Mixin-free launch hooks nothing, and once the root is
        // unknown nothing is left to mark.
        if !self.host.game_mixin_hooked(ANY_GAME_CLASS)
            || self.host.counted_unknown_calls() != before
            || self.io_file_unknown("/")
        {
            return;
        }
        if game_class(&r.owner) {
            self.note_game_mixin_hooked_answer(r);
            return;
        }
        let Some(class) = operands
            .into_iter()
            .find_map(|value| self.game_class_of(value))
        else {
            return;
        };
        // The cause names the operand's class and the call that used it.
        self.note_game_mixin_hooked_answer(&MethodRef {
            owner: class,
            name: format!("<value of {}#{}>", r.owner, r.name),
            descriptor: r.descriptor.clone(),
        });
    }

    /// [`Self::note_outside_answer`] for a call that threw: a Java throw is an answer too, which
    /// the code it skipped could have changed. Any other error (a refusal, a bound) answered
    /// nothing.
    pub(crate) fn note_outside_throw<'v>(
        &mut self,
        r: &MethodRef,
        operands: impl IntoIterator<Item = &'v Value>,
        error: &NativeError,
        before: usize,
    ) {
        if matches!(error, NativeError::UncaughtException { .. }) {
            self.note_outside_answer(r, operands, before);
        }
    }

    /// The game class `value` is an object of, or names: a `Class` of a game class, a host
    /// object of one (or, when its class is not known, declared as one), or a jar object whose
    /// first superclass outside the jar is one.
    fn game_class_of(&self, value: &Value) -> Option<String> {
        if let Some(name) = crate::runtime::host_class::class_name(value) {
            return game_class(name).then(|| name.to_owned());
        }
        let class = match value {
            Value::Host(handle) => match handle.class() {
                Some(class) => class.to_owned(),
                None => {
                    return handle
                        .declared_types()
                        .iter()
                        .find(|class| game_class(class))
                        .map(|class| (*class).to_owned());
                }
            },
            _ => crate::runtime::class_of_value(value)?,
        };
        if game_class(&class) {
            return Some(class);
        }
        self.game_superclass(&class)
    }

    /// The first superclass of jar class `class` outside the jar, when it is a game class.
    fn game_superclass(&self, class: &str) -> Option<String> {
        let mut current = class;
        for _ in 0..crate::runtime::MAX_SUPERCLASS_WALK {
            let super_name = self.class(current)?.super_name.as_str();
            if super_name.is_empty() {
                return None;
            }
            if self.class(super_name).is_none() {
                return game_class(super_name).then(|| super_name.to_owned());
            }
            current = super_name;
        }
        None
    }

    /// w1220 P5 audit: the JVM initializes a jar class's superclass, and a superinterface,
    /// before the class. Of a game class that is its `<clinit>`, which a selected Mixin may
    /// have woven and which the host answers by never running it (`ensure_initialized` does
    /// nothing for a class outside the jar). [`Self::note_game_mixin_hooked_answer`] with
    /// `class`'s `<clinit>` as the cause.
    pub(crate) fn note_game_class_initialized(&mut self, class: &str) {
        if !self.host.game_mixin_hooked(class) || self.io_file_unknown("/") {
            return;
        }
        self.note_game_mixin_hooked_answer(&MethodRef {
            owner: class.to_owned(),
            name: "<clinit>".into(),
            descriptor: "()V".into(),
        });
    }
}

/// Settle what the selected game-target Mixins hook (module docs): `changes` is the embedder's
/// Mixin-changed member set (`None` when unknown), joined with the runtime's own selection over
/// every vanilla class. `HostContext::settle_selected_mixins`.
pub(crate) fn settle(runtime: &mut Runtime<'_, StdHost>, changes: Option<Vec<String>>) {
    let hooks = match changes {
        Some(changes) if !changes.iter().any(|c| c.is_empty() || c == "?") => {
            let mut targets: BTreeSet<String> = changes
                .iter()
                .map(|c| c.split_once('#').map_or(c.as_str(), |(owner, _)| owner))
                .filter(|owner| game_class(owner))
                .map(str::to_owned)
                .collect();
            for class in vanilla_class_names() {
                if game_class(class) && !runtime.selected_mixins_targeting(class).is_empty() {
                    targets.insert(class.to_owned());
                }
            }
            GameMixinHooks::known(targets)
        }
        _ => GameMixinHooks::Unknown,
    };
    runtime.host.game_mixin_hooks = hooks;
}

#[cfg(test)]
mod tests {
    use super::GameMixinHooks;
    use crate::runtime::clinit_hooks::{ClinitHooks, revoke};

    /// F1 review P2-3: one late reselection makes both views of the selected plan unknown,
    /// the host's game-Mixin hooks and the codec gate alike. Revert: dropping the generation
    /// test from `GameMixinHooks::any` keeps the first view known.
    #[test]
    fn a_late_reselection_makes_both_views_unknown() {
        let none: [&str; 0] = [];
        let hooks = GameMixinHooks::known(Default::default());
        let gate = ClinitHooks::from_selectors(&none);
        assert!(!hooks.any());
        assert!(!gate.hides("net/minecraft/resources/Identifier"));
        revoke();
        assert!(hooks.any());
        assert!(gate.hides("net/minecraft/resources/Identifier"));
        // Selections read after it are current again.
        assert!(!GameMixinHooks::known(Default::default()).any());
    }
}

//! Which classes' static initialization the selected Mixin plan may have
//! changed, so the host does not answer their codec constants with vanilla's.
//!
//! The host answers a game class's `static final` codec (`Ingredient.CODEC`,
//! `BlockPredicate.CODEC`, `Ingredient.CONTENTS_STREAM_CODEC`, ...) with a
//! model of the value vanilla's `<clinit>` stores (`dfu_codec.rs`,
//! `game_codecs.rs`, the HotSpot bridge's `DfuCodecs`). On HotSpot a Mixin
//! into a game class is never woven: game classes are shims, and the host
//! models them. So a selected Mixin that changes what `<clinit>` stores is
//! simply missing, and the vanilla answer is wrong. Fabric API 0.168.0's own
//! `IngredientMixin` is one: it wraps `Ingredient.CODEC` and both stream
//! codecs for custom ingredients. Lithostitched's `BlockPredicateMixin` wraps
//! `BlockPredicate.CODEC`.
//!
//! The rule: a codec-typed static field of a class that any selected Mixin
//! targets (any member, the whole class, or a class-tweaker enum extension) is
//! counted, with a placeholder that names nothing. Why any member, not only
//! `<clinit>`: a `<clinit>` that calls its own class's static helper
//! (`CODEC = createCodec()`) reads the hooked helper, and the host has no
//! game bytecode to tell which members `<clinit>` reaches. The cost is a few
//! counted constants on classes with unrelated hooks.
//!
//! This is the bridge's existing rule for values answered from a class's 26.3
//! bytecode (`State::mixin_targeted` over `GameMixins.targeted`, wave 1220
//! P4): any selected Mixin on the class counts the answer. A narrower
//! `<clinit>`-only rule was tried and rejected. It would hand out vanilla
//! codecs when a hooked same-class helper builds them. Also, an active
//! non-builtin Mixin `IExtension` (counted once, at `Extensions#preApply`) runs
//! on every targeted class in real Fabric and may rewrite its `<clinit>`.
//! On the 198 pack the whole-class rule costs 24 server entrypoints that read
//! `Identifier`, `BlockPos` and similar codecs. Getting them back needs each
//! modelled `<clinit>`'s call closure and the extension's behaviour, not a
//! narrower selector.
//!
//! What this does not see:
//!
//! * a Mixin into a *different* game class that the hooked owner's
//!   `<clinit>` calls (an `ExtraCodecs` helper, say). That needs the 26.3
//!   call closure of each modelled `<clinit>`, which the opt-in
//!   game-file-effects proofs carry and the default launch does not;
//! * non-codec answers about a targeted class: its other static answers and
//!   its instance answers are not gated here, except `Identifier.toString`
//!   below (the bridge's P4 item and entity surfaces have their own gate).
//!   "Any selected Mixin on the class counts the answer" is this module's
//!   rule for codec constants and that one method, not a host-wide one.
//!
//! `Identifier.toString` (F1 review P1-1). The host answers it with the id's
//! text, a fresh String per call, as vanilla does. c2me's `opts.allocs`
//! `MixinIdentifier` (applied on the 198 pack) `@Overwrite`s it to cache the
//! String per instance, so `id.toString() == id.toString()` holds in the real
//! game. So a top-level `toString` (the host's `host_object_method` and the
//! runtime's `invoke_host_object_method`, which every direct call, method
//! reference and JVM shim call reaches) and the runtime's `String.valueOf`
//! (`runtime_value_of`, which returns that same String) are counted while the plan hides
//! `Identifier`, and remembered like a codec constant before any plan
//! applies. A text nested in another object's `toString` (a list, a map) is
//! not gated: that String is a fresh concatenation either way.
//!
//! c2me's cache, modelled ([`IdentifierText`]). When the loader proves that the
//! only things real Fabric does to `Identifier` are c2me's pinned
//! `MixinIdentifier` and Mixins that touch neither `toString` nor a static
//! ([`ClinitHooks::with_identifier_cache`]; the proof is the HotSpot loader's
//! `IdentifierText.java`), the first `toString` of each instance is kept and
//! every later one answers that same String. Then:
//!
//! * `Identifier`'s codec constants are vanilla's again: no pinned Mixin
//!   changes `<clinit>`, and the proof covers every live Mixin extension.
//! * The cache itself is the HotSpot bridge's (`bridge/identifier_text.rs`),
//!   because only there does a String have an identity. A `toString` that
//!   reaches *this* host was not answered from the cache (the bridge could not
//!   tell which Java object the handle is), so it stays counted.
//! * An answer the resolve-time pass gave before selection stays uncounted:
//!   the text is right, and the pass counts every String `==` itself.
//!
//! Known residual: a codec the host models that encodes through
//! `Identifier::toString` inside its own model builds a fresh String.
//!
//! Reads made before the HotSpot loader's `Plan::open` (the resolve-time
//! bootstrap pass, `bootstrap_mixins.rs`, and the interpreted config plugins)
//! can't be gated: the selection doesn't exist yet. Marking them unknown
//! refuses the 198 pack at bettercombat's `DataComponents.<clinit>` TAIL
//! callback, which reads `Identifier.CODEC`, and a failed bootstrap callback
//! is a start failure. So the host answers them from the vanilla models and
//! *remembers* each one ([`ClinitGate::note_answer`]). When the loader
//! settles the selection ([`crate::runtime::StdHost::settle_clinit_hooks`]), every
//! remembered constant whose owner the selection hides is counted once, as
//! `<owner>#<name>(answered by the resolve-time pass before Mixin's
//! selection)<descriptor>`. The value already handed out can't be taken back,
//! but the run can no longer report clean (F1 review P2-2, the coordinator's
//! ruling). A selection that is never read (a failed selection, an unreadable
//! answer) settles as [`ClinitHooks::Unknown`] and counts every remembered
//! read. A late reselection after that counts nothing more: a Mixin selected
//! late can't apply to a class the pass already initialized.
//!
//! The selection comes from Java (`Configs.gameFileHooks`, the same selectors
//! the game-file-effects audit uses) after Mixin selected every config.
//! Before that, while plugins run (`onLoad` and `shouldApplyMixin` are mod
//! code), it is unknown, and every codec constant is counted. A late
//! reselection ([`revoke`]) makes it unknown again for the rest of the run.
//! A host that never settles one (the interpreter, which refuses any pack
//! with a Mixin) answers as before; what it remembers is never read.

use std::collections::BTreeSet;

/// The selection generation, bumped by every late Mixin reselection: a
/// selection read at an older generation is stale. One counter for every view
/// of the selected plan: [`ClinitHooks::Known`] here and
/// `game_mixin_hooks::GameMixinHooks::Known` (F1 review P2-3: one install, one
/// revocation). Process-wide, because the reselection native has no host to
/// reach; per test thread in unit tests, so a test that revokes can't turn
/// another test's selection stale.
#[cfg(not(test))]
static GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
#[cfg(test)]
thread_local! {
    static GENERATION: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// The current selection generation (see [`GENERATION`]).
#[cfg(not(test))]
pub(crate) fn generation() -> u64 {
    GENERATION.load(std::sync::atomic::Ordering::SeqCst)
}

/// The current selection generation (see [`GENERATION`]).
#[cfg(test)]
pub(crate) fn generation() -> u64 {
    GENERATION.with(std::cell::Cell::get)
}

/// Mixin selected again after the plan's selection was read (a mod class
/// loaded a config late). Every installed selection becomes unknown: the
/// codec gate's and the host's game-Mixin hooks alike.
#[cfg(not(test))]
pub fn revoke() {
    GENERATION.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
}

/// [`revoke`] for this test thread (see [`GENERATION`]).
#[cfg(test)]
pub fn revoke() {
    GENERATION.with(|g| g.set(g.get() + 1));
}

/// Kept for the tests that held it while the generation was process-wide in
/// tests too; harmless now that it is per thread.
#[cfg(test)]
pub(crate) fn test_guard() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

/// What the selected Mixin plan may have changed in the game's classes.
#[derive(Debug, Clone, Default)]
pub enum ClinitHooks {
    /// No Mixin plan applies to this host: nothing is hidden.
    #[default]
    NotApplicable,
    /// A plan applies but its selection is not known (yet): every codec
    /// constant is hidden.
    Unknown,
    /// The selected plan's targets (internal names), read at `generation`.
    Known {
        owners: BTreeSet<String>,
        generation: u64,
        /// The plan's effect on `Identifier` is exactly c2me's per-instance
        /// `toString` cache (module docs).
        identifier_cached: bool,
        /// The plan's sole Mixin on `Ingredient` is pinned Fabric API 0.168.0's
        /// `IngredientMixin` (`fabric_ingredient_codec.rs`).
        fabric_ingredient_codec: bool,
    },
}

/// What `Identifier.toString()` answers under the selected plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdentifierText {
    /// Vanilla's: a fresh String per call.
    Vanilla,
    /// c2me's: one String per instance, made by its first `toString`.
    Cached,
    /// Not known: a selected Mixin may do anything to it, so it is counted.
    Counted,
}

/// What `Ingredient`'s static codecs (`CODEC`, `CONTENTS_STREAM_CODEC`,
/// `OPTIONAL_CONTENTS_STREAM_CODEC`) answer under the selected plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IngredientCodec {
    /// Vanilla's: no selected Mixin targets `Ingredient`.
    Vanilla,
    /// Pinned Fabric API 0.168.0 (`IngredientMixin`) is the sole Mixin on `Ingredient`.
    FabricApi,
    /// Not known, or another/modified Mixin applies: counted.
    Counted,
}

impl ClinitHooks {
    /// The selection from Java's selectors: `"?"` alone is unknown; otherwise
    /// each is `owner` (the whole class) or `owner#member` (a member selector
    /// such as `<clinit>`, `<clinit>()V` or `foo(I)V`). Only the owner
    /// matters (module docs). A malformed selector makes the whole selection
    /// unknown rather than dropping it.
    pub fn from_selectors<S: AsRef<str>>(selectors: &[S]) -> Self {
        let mut owners = BTreeSet::new();
        for selector in selectors {
            let selector = selector.as_ref();
            let owner = selector
                .split_once('#')
                .map_or(selector, |(owner, _)| owner);
            if owner.is_empty() || owner == "?" || owner.contains('.') || owner != owner.trim() {
                return Self::Unknown;
            }
            owners.insert(owner.to_owned());
        }
        Self::Known {
            owners,
            generation: generation(),
            identifier_cached: false,
            fabric_ingredient_codec: false,
        }
    }

    /// The loader proved the plan's effect on `Identifier` to be exactly c2me's
    /// per-instance `toString` cache (module docs). An unknown selection stays
    /// unknown.
    #[must_use]
    pub fn with_identifier_cache(mut self) -> Self {
        if let Self::Known {
            identifier_cached, ..
        } = &mut self
        {
            *identifier_cached = true;
        }
        self
    }

    /// The loader proved the plan's sole Mixin on `Ingredient` to be pinned
    /// Fabric API 0.168.0's `IngredientMixin` (`fabric_ingredient_codec.rs`).
    /// An unknown selection stays unknown.
    #[must_use]
    pub fn with_fabric_ingredient_codec(mut self) -> Self {
        if let Self::Known {
            fabric_ingredient_codec,
            ..
        } = &mut self
        {
            *fabric_ingredient_codec = true;
        }
        self
    }

    /// What `Identifier.toString()` answers under this selection.
    pub fn identifier_text(&self) -> IdentifierText {
        match self {
            Self::NotApplicable => IdentifierText::Vanilla,
            Self::Known {
                owners,
                generation,
                identifier_cached,
                ..
            } if *generation == self::generation() => {
                if !owners.contains(crate::runtime::host_ids::IDENTIFIER) {
                    IdentifierText::Vanilla
                } else if *identifier_cached {
                    IdentifierText::Cached
                } else {
                    IdentifierText::Counted
                }
            }
            Self::Unknown | Self::Known { .. } => IdentifierText::Counted,
        }
    }

    /// What `Ingredient`'s static stream codecs answer under this selection.
    pub fn ingredient_codec(&self) -> IngredientCodec {
        match self {
            Self::NotApplicable => IngredientCodec::Vanilla,
            Self::Known {
                owners,
                generation,
                fabric_ingredient_codec,
                ..
            } if *generation == self::generation() => {
                if !owners.contains(crate::runtime::fabric_ingredient_codec::INGREDIENT) {
                    IngredientCodec::Vanilla
                } else if *fabric_ingredient_codec {
                    IngredientCodec::FabricApi
                } else {
                    IngredientCodec::Counted
                }
            }
            Self::Unknown | Self::Known { .. } => IngredientCodec::Counted,
        }
    }

    /// What `Ingredient.CODEC` answers under this selection. Fabric API's
    /// replacement builds `CustomIngredientImpl.CODEC` from `Identifier.CODEC`,
    /// so it also requires `Identifier`'s statics not to be hidden.
    pub fn ingredient_dfu_codec(&self) -> IngredientCodec {
        match self.ingredient_codec() {
            IngredientCodec::FabricApi if self.hides(crate::runtime::host_ids::IDENTIFIER) => {
                IngredientCodec::Counted
            }
            other => other,
        }
    }

    /// Whether a static codec constant of `owner` may differ from vanilla's.
    pub fn hides(&self, owner: &str) -> bool {
        match self {
            Self::NotApplicable => false,
            Self::Unknown => true,
            // c2me's proven cache changes no static.
            Self::Known { .. } if owner == crate::runtime::host_ids::IDENTIFIER => {
                self.identifier_text() == IdentifierText::Counted
            }
            Self::Known {
                owners, generation, ..
            } => *generation != self::generation() || owners.contains(owner),
        }
    }
}

/// The host's gate: the current [`ClinitHooks`], and the codec constants
/// answered before any plan applied (module docs).
#[derive(Debug, Clone, Default)]
pub struct ClinitGate {
    hooks: ClinitHooks,
    /// `(owner, name, descriptor)` of each codec constant answered while the
    /// hooks were [`ClinitHooks::NotApplicable`].
    before_selection: BTreeSet<(String, String, String)>,
}

/// What the retroactive count's key says after the field name.
pub const BEFORE_SELECTION: &str = "answered by the resolve-time pass before Mixin's selection";

impl ClinitGate {
    /// Whether a static codec constant of `owner` may differ from vanilla's.
    pub fn hides(&self, owner: &str) -> bool {
        self.hooks.hides(owner)
    }

    /// `get_static` is about to answer the codec constant `r` from a model
    /// (or `Identifier.toString` is answered): remember it if no plan applies
    /// yet (module docs). A read no model answers is counted at the time and
    /// remembered too; settling then counts it a second time, under its own
    /// key: an extra count, never a missing one.
    pub(crate) fn note_answer(&mut self, r: &crate::runtime::MethodRef) {
        if matches!(self.hooks, ClinitHooks::NotApplicable) {
            self.before_selection
                .insert((r.owner.clone(), r.name.clone(), r.descriptor.clone()));
        }
    }
}

impl crate::runtime::StdHost {
    /// Install what the selected plan may have changed, without settling it
    /// (module docs): the HotSpot loader sets [`ClinitHooks::Unknown`] before
    /// Mixin selection runs any plugin.
    pub fn set_clinit_hooks(&mut self, hooks: ClinitHooks) {
        self.clinit_hooks.hooks = hooks;
    }

    /// Install the plan's selection once Mixin made it (or
    /// [`ClinitHooks::Unknown`] when it can't be read), and count each codec
    /// constant answered before any plan applied whose owner it hides (module
    /// docs). Answers how many were counted.
    pub fn settle_clinit_hooks(&mut self, hooks: ClinitHooks) -> usize {
        let answered = std::mem::take(&mut self.clinit_hooks.before_selection);
        let mut counted = 0;
        for (owner, name, descriptor) in answered {
            if hooks.hides(&owner) {
                let r = crate::runtime::MethodRef {
                    owner,
                    name,
                    descriptor: format!("({BEFORE_SELECTION}){descriptor}"),
                };
                // Only the count matters: the value was handed out already.
                let _ = self.unknown_host_call(&r);
                counted += 1;
            }
        }
        self.clinit_hooks.hooks = hooks;
        counted
    }

    /// Whether a static codec constant of `owner` may differ from vanilla's,
    /// for a caller that builds the constant itself (the HotSpot bridge's
    /// real DFU codecs and counted-codec names).
    pub fn clinit_hooked(&self, owner: &str) -> bool {
        self.clinit_hooks.hides(owner)
    }

    /// What `Identifier.toString()` answers under the settled plan, for the
    /// HotSpot bridge, which keeps c2me's cache (`bridge/identifier_text.rs`).
    pub fn identifier_text(&self) -> IdentifierText {
        self.clinit_hooks.hooks.identifier_text()
    }

    /// What `Ingredient`'s static stream codecs answer under the settled plan
    /// (`fabric_ingredient_codec.rs`).
    pub fn ingredient_codec(&self) -> IngredientCodec {
        self.clinit_hooks.hooks.ingredient_codec()
    }

    /// What `Ingredient.CODEC` answers under the settled plan
    /// (`fabric_ingredient_codec.rs`).
    pub fn ingredient_dfu_codec(&self) -> IngredientCodec {
        self.clinit_hooks.hooks.ingredient_dfu_codec()
    }
}

/// `Identifier.toString()`, the one instance answer this gate also covers
/// (module docs, "`Identifier.toString`").
pub(crate) fn identifier_to_string() -> crate::runtime::MethodRef {
    crate::runtime::MethodRef {
        owner: crate::runtime::host_ids::IDENTIFIER.into(),
        name: "toString".into(),
        descriptor: "()Ljava/lang/String;".into(),
    }
}

/// The host kinds that are `Identifier` objects.
pub(crate) fn is_identifier_kind(kind: crate::runtime::host_ref::HostKind) -> bool {
    matches!(
        kind,
        crate::runtime::host_ref::HostKind::Identifier | crate::runtime::host_ref::HostKind::FabricStaticIdentifier
    )
}

impl crate::runtime::StdHost {
    /// [`crate::runtime::Host::identifier_text_hooked`]: counted while the plan hides
    /// `Identifier`, or caches its text and the caller had no cache to answer
    /// from; before any plan applies, answered and remembered, so
    /// [`Self::settle_clinit_hooks`] counts it if the selection hides
    /// `Identifier` (module docs).
    pub(crate) fn identifier_text_hooked_impl(&mut self) -> bool {
        if self.identifier_text() != IdentifierText::Vanilla {
            return true;
        }
        self.clinit_hooks.note_answer(&identifier_to_string());
        false
    }
}

/// Whether `descriptor` (a field descriptor) is a codec type the host models
/// for static constants: DFU's `Codec`/`MapCodec` family or the game's
/// `StreamCodec`.
pub(crate) fn is_codec_descriptor(descriptor: &str) -> bool {
    // `StringRepresentable$EnumCodec` (`Direction.CODEC` and friends) is not
    // one of `host_codec`'s opaque types; no model answers those statics
    // today, but any later one must sit behind this gate too (F1 review P3-3).
    descriptor == "Lnet/minecraft/util/StringRepresentable$EnumCodec;"
        || descriptor
            .strip_prefix('L')
            .and_then(|rest| rest.strip_suffix(';'))
            .is_some_and(crate::runtime::host_codec::is_opaque_type)
}

#[cfg(test)]
mod tests {
    use super::*;

    const INGREDIENT: &str = "net/minecraft/world/item/crafting/Ingredient";

    #[test]
    fn selectors_name_their_owners() {
        let _guard = test_guard();
        let hooks = ClinitHooks::from_selectors(&[
            format!("{INGREDIENT}#<clinit>"),
            "net/minecraft/world/level/block/Blocks#<clinit>()V".to_owned(),
            "net/minecraft/core/BlockPos#offset(III)Lnet/minecraft/core/BlockPos;".to_owned(),
            "net/fabricmc/fabric/impl/lookup/ApiLookupImpl".to_owned(),
        ]);
        assert!(hooks.hides(INGREDIENT));
        assert!(hooks.hides("net/minecraft/world/level/block/Blocks"));
        // Any member of the owner, not only <clinit> (module docs).
        assert!(hooks.hides("net/minecraft/core/BlockPos"));
        assert!(hooks.hides("net/fabricmc/fabric/impl/lookup/ApiLookupImpl"));
        assert!(!hooks.hides("net/minecraft/resources/Identifier"));
    }

    #[test]
    fn unknown_and_malformed_selections_hide_everything() {
        let _guard = test_guard();
        assert!(ClinitHooks::from_selectors(&["?"]).hides(INGREDIENT));
        assert!(ClinitHooks::from_selectors(&["net.minecraft.Foo"]).hides(INGREDIENT));
        assert!(ClinitHooks::from_selectors(&["#<clinit>"]).hides(INGREDIENT));
        assert!(ClinitHooks::Unknown.hides(INGREDIENT));
        assert!(!ClinitHooks::NotApplicable.hides(INGREDIENT));
        // An empty selection hides nothing.
        let none: [&str; 0] = [];
        assert!(!ClinitHooks::from_selectors(&none).hides(INGREDIENT));
    }

    #[test]
    fn a_late_reselection_revokes_every_known_selection() {
        let _guard = test_guard();
        let none: [&str; 0] = [];
        let hooks = ClinitHooks::from_selectors(&none);
        assert!(!hooks.hides(INGREDIENT));
        revoke();
        assert!(hooks.hides(INGREDIENT));
        assert!(hooks.hides("net/minecraft/resources/Identifier"));
        // A selection read after the revocation is current again.
        assert!(!ClinitHooks::from_selectors(&none).hides(INGREDIENT));
    }

    fn field(owner: &str, name: &str, descriptor: &str) -> crate::runtime::MethodRef {
        crate::runtime::MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        }
    }

    /// `get_static` of `r`: the answer and whether it was counted.
    fn read(host: &mut crate::runtime::StdHost, r: &crate::runtime::MethodRef) -> (crate::runtime::Value, bool) {
        use crate::runtime::Host;
        let before = host.unknown_host_call_count();
        let value = host.get_static(r).unwrap();
        (value, host.unknown_host_call_count() > before)
    }

    /// F1 review P2-2: a codec constant the resolve-time pass read before any
    /// plan applied is counted once the selection settles and hides its
    /// owner; one of a class the selection leaves alone is not. A selection
    /// that can't be read counts every remembered read, and a read under
    /// `Unknown` (Plan::open, while plugins run) is counted on the spot, not
    /// remembered again.
    #[test]
    fn a_codec_answered_before_selection_is_counted_once_the_selection_hides_it() {
        let _guard = test_guard();
        let ingredient = field(INGREDIENT, "CODEC", "Lcom/mojang/serialization/Codec;");
        let identifier = field(
            "net/minecraft/resources/Identifier",
            "CODEC",
            "Lcom/mojang/serialization/Codec;",
        );
        let pass_key = |r: &crate::runtime::MethodRef| {
            format!("{}#{}({BEFORE_SELECTION}){}", r.owner, r.name, r.descriptor)
        };
        let count = |host: &crate::runtime::StdHost, key: &str| {
            host.unknown_host_calls()
                .into_iter()
                .find(|(k, _)| k == key)
                .map_or(0, |(_, n)| n)
        };

        // The pass reads both, twice: answered, uncounted, remembered once each.
        let mut host = crate::runtime::StdHost::new();
        for r in [&ingredient, &identifier, &ingredient, &identifier] {
            let (_, counted) = read(&mut host, r);
            assert!(!counted, "{}", r.owner);
        }
        // Plan::open: unknown while plugins run; reads there count directly.
        host.set_clinit_hooks(ClinitHooks::Unknown);
        assert!(read(&mut host, &identifier).1);
        // Fabric API's selection hides Ingredient only.
        let settled = host.settle_clinit_hooks(ClinitHooks::from_selectors(&[format!(
            "{INGREDIENT}#<clinit>"
        )]));
        assert_eq!(settled, 1);
        assert_eq!(count(&host, &pass_key(&ingredient)), 1);
        assert_eq!(count(&host, &pass_key(&identifier)), 0);
        // Settling again finds nothing left to count.
        let none: [&str; 0] = [];
        assert_eq!(
            host.settle_clinit_hooks(ClinitHooks::from_selectors(&none)),
            0
        );

        // A selection that can't be read counts every remembered read.
        let mut host = crate::runtime::StdHost::new();
        read(&mut host, &ingredient);
        read(&mut host, &identifier);
        assert_eq!(host.settle_clinit_hooks(ClinitHooks::Unknown), 2);
        assert_eq!(count(&host, &pass_key(&identifier)), 1);
    }

    /// F1 review P1-1: `Identifier.toString()` is answered (a fresh String,
    /// as vanilla's) unless the plan hides `Identifier`, when it is counted:
    /// c2me's applied `MixinIdentifier` caches it per instance. An answer
    /// given before any plan applied is counted when such a plan settles.
    #[test]
    fn identifier_to_string_is_counted_while_the_plan_hides_identifier() {
        use crate::runtime::Host;
        let _guard = test_guard();
        let id = crate::runtime::Value::Host(crate::runtime::host_ref::HostRef::new(
            crate::runtime::host_ref::HostKind::Identifier,
            "minecraft:stone",
        ));
        let r = identifier_to_string();
        let call = |host: &mut crate::runtime::StdHost| {
            let before = host.unknown_host_call_count();
            let value = host.invoke_instance(&r, &id, &[]).unwrap();
            (value, host.unknown_host_call_count() > before)
        };
        let pass_key = format!(
            "{}#toString({BEFORE_SELECTION})()Ljava/lang/String;",
            crate::runtime::host_ids::IDENTIFIER
        );
        let count = |host: &crate::runtime::StdHost, key: &str| {
            host.unknown_host_calls()
                .into_iter()
                .find(|(k, _)| k == key)
                .map_or(0, |(_, n)| n)
        };

        // No plan, then one that leaves Identifier alone: answered.
        let mut host = crate::runtime::StdHost::new();
        let (value, counted) = call(&mut host);
        assert_eq!(value, crate::runtime::Value::Ref(Some("minecraft:stone".into())));
        assert!(!counted);
        assert_eq!(
            host.settle_clinit_hooks(ClinitHooks::from_selectors(&[format!(
                "{INGREDIENT}#<clinit>"
            )])),
            0
        );
        assert!(!call(&mut host).1);
        assert_eq!(count(&host, &pass_key), 0);

        // A plan with a Mixin on Identifier: the earlier answer is counted
        // at settle, and every later call is counted.
        let mut host = crate::runtime::StdHost::new();
        assert!(!call(&mut host).1);
        assert_eq!(
            host.settle_clinit_hooks(ClinitHooks::from_selectors(&[format!(
                "{}#toString()Ljava/lang/String;",
                crate::runtime::host_ids::IDENTIFIER
            )])),
            1
        );
        assert_eq!(count(&host, &pass_key), 1);
        assert!(call(&mut host).1);
        assert_eq!(
            count(
                &host,
                &format!(
                    "{}#toString()Ljava/lang/String;",
                    crate::runtime::host_ids::IDENTIFIER
                )
            ),
            1
        );
    }

    /// A plan proven to be c2me's `toString` cache: the codec constants are
    /// vanilla's again and nothing answered earlier is counted, but a
    /// `toString` that reaches the host was not answered from the bridge's
    /// cache, so it is counted. A late reselection takes the proof back.
    #[test]
    fn a_proven_identifier_cache_frees_the_codecs_and_counts_host_text() {
        use crate::runtime::Host;
        let _guard = test_guard();
        let id = crate::runtime::Value::Host(crate::runtime::host_ref::HostRef::new(
            crate::runtime::host_ref::HostKind::Identifier,
            "minecraft:stone",
        ));
        let codec = field(
            crate::runtime::host_ids::IDENTIFIER,
            "CODEC",
            "Lcom/mojang/serialization/Codec;",
        );
        let r = identifier_to_string();
        let selectors = [
            format!(
                "{}#toString()Ljava/lang/String;",
                crate::runtime::host_ids::IDENTIFIER
            ),
            format!("{INGREDIENT}#<clinit>"),
        ];
        let mut host = crate::runtime::StdHost::new();
        assert_eq!(host.identifier_text(), IdentifierText::Vanilla);
        // The resolve-time pass reads both before any plan applies.
        host.invoke_instance(&r, &id, &[]).unwrap();
        read(&mut host, &codec);
        host.set_clinit_hooks(ClinitHooks::Unknown);
        assert_eq!(host.identifier_text(), IdentifierText::Counted);
        let cached = ClinitHooks::from_selectors(&selectors).with_identifier_cache();
        assert_eq!(host.settle_clinit_hooks(cached), 0);
        assert_eq!(host.identifier_text(), IdentifierText::Cached);
        assert!(!read(&mut host, &codec).1);
        // Another hooked owner's constants stay counted.
        assert!(
            read(
                &mut host,
                &field(INGREDIENT, "CODEC", "Lcom/mojang/serialization/Codec;")
            )
            .1
        );
        let before = host.unknown_host_call_count();
        host.invoke_instance(&r, &id, &[]).unwrap();
        assert_eq!(host.unknown_host_call_count(), before + 1);
        revoke();
        assert_eq!(host.identifier_text(), IdentifierText::Counted);
        assert!(read(&mut host, &codec).1);

        // The proof says nothing where no Mixin targets Identifier, and cannot
        // make an unknown selection known.
        let none: [&str; 0] = [];
        assert_eq!(
            ClinitHooks::from_selectors(&none)
                .with_identifier_cache()
                .identifier_text(),
            IdentifierText::Vanilla
        );
        assert_eq!(
            ClinitHooks::Unknown
                .with_identifier_cache()
                .identifier_text(),
            IdentifierText::Counted
        );
    }

    /// Fabric API 0.168.0's `IngredientMixin` hooks `Ingredient.<clinit>`
    /// (`injectCodec` at TAIL, two `@ModifyExpressionValue`s on the stream
    /// codecs). With it selected, neither the DFU codec nor the stream codecs
    /// are vanilla's, so none is answered; another class's constant still is.
    #[test]
    fn a_hooked_owners_codec_constants_are_counted() {
        let _guard = test_guard();
        let constants = [
            field(INGREDIENT, "CODEC", "Lcom/mojang/serialization/Codec;"),
            field(
                INGREDIENT,
                "CONTENTS_STREAM_CODEC",
                "Lnet/minecraft/network/codec/StreamCodec;",
            ),
        ];
        let identifier = field(
            "net/minecraft/resources/Identifier",
            "CODEC",
            "Lcom/mojang/serialization/Codec;",
        );
        // No plan: the vanilla models answer, uncounted.
        let mut host = crate::runtime::StdHost::new();
        for r in &constants {
            let (_, counted) = read(&mut host, r);
            assert!(!counted, "{}", r.name);
        }
        let (_, counted) = read(&mut host, &identifier);
        assert!(!counted);
        // Fabric API's selection.
        let mut host = crate::runtime::StdHost::new();
        host.set_clinit_hooks(ClinitHooks::from_selectors(&[format!(
            "{INGREDIENT}#<clinit>"
        )]));
        for r in &constants {
            let (value, counted) = read(&mut host, r);
            assert!(counted, "{}", r.name);
            // A placeholder that names nothing: never the field's own handle.
            assert_eq!(
                crate::runtime::host_codec::static_codec_field(&value),
                None,
                "{}",
                r.name
            );
            assert!(
                crate::runtime::host_codec::opaque_codec_type(&value).is_some(),
                "{}",
                r.name
            );
        }
        let (_, counted) = read(&mut host, &identifier);
        assert!(!counted);
        // Unknown (plugins still selecting): every codec constant counts.
        host.set_clinit_hooks(ClinitHooks::Unknown);
        let (_, counted) = read(&mut host, &identifier);
        assert!(counted);
    }

    #[test]
    fn codec_descriptors() {
        assert!(is_codec_descriptor("Lcom/mojang/serialization/Codec;"));
        assert!(is_codec_descriptor("Lcom/mojang/serialization/MapCodec;"));
        assert!(is_codec_descriptor(
            "Lnet/minecraft/network/codec/StreamCodec;"
        ));
        assert!(is_codec_descriptor(
            "Lnet/minecraft/util/StringRepresentable$EnumCodec;"
        ));
        assert!(!is_codec_descriptor(
            "Lnet/minecraft/world/level/block/Block;"
        ));
        assert!(!is_codec_descriptor("I"));
    }
}

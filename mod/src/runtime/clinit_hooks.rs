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
//! The rule: a codec-typed static field is counted, with a placeholder that
//! names nothing, when a selected Mixin hooks its class's `<clinit>` (any
//! descriptor), or may touch the whole class (an opaque Mixin: a config
//! plugin, a non-default refmap, `@Implements`, an unreadable class, a
//! wildcard selector), or a class tweaker extends the enum.
//!
//! The selectors are `Configs.gameFileHooks` without the whole-owner widening
//! a counted non-builtin `IExtension` forces in the game-file-effects audit
//! (`Weaving.clinitHooks`). Decaf's policy for an extension that may cancel or
//! adjust mixins H5a applies is one count per launch
//! (`Extensions#preApply`), so the run is never clean; widening every target
//! to its whole class here hid `Identifier`'s and `BlockPos`'s codecs on the
//! 198 (24 entrypoints lost) for that same uncertainty.
//!
//! What this does not see:
//!
//! * a Mixin into a method that a modelled `<clinit>` *calls* while it
//!   initializes, in its own class (`CODEC = createCodec()`) or another (an
//!   `ExtraCodecs` helper). That needs the 26.3 call closure of each modelled
//!   `<clinit>`, which the opt-in game-file-effects proofs carry and the
//!   default launch does not. A hooked method the codec calls when *used* is
//!   not this module's: that call goes through the host;
//! * reads made before the HotSpot loader's `Plan::open`: the resolve-time
//!   bootstrap pass (`bootstrap_mixins.rs`) and the interpreted config
//!   plugins keep the vanilla models. Marking those unknown refuses the 198
//!   pack at bettercombat's `DataComponents.<clinit>` TAIL callback, which
//!   reads `Identifier.CODEC`; an exact gate there needs a superset of the
//!   declared Mixin targets (plugins' `getMixins` included) at resolve time.
//!
//! The selection comes from Java (`FabricClassLoader.selectedGameHooks`)
//! after Mixin selected every config.
//! Before that, while plugins run (`onLoad` and `shouldApplyMixin` are mod
//! code), it is unknown, and every codec constant is counted. A late
//! reselection ([`revoke`]) makes it unknown again for the rest of the run.
//! A host that never installs one (the interpreter, which refuses any pack
//! with a Mixin) answers as before.

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicU64, Ordering};

/// Bumped by every late Mixin reselection: a [`ClinitHooks::Known`] from an
/// older generation is stale.
static GENERATION: AtomicU64 = AtomicU64::new(0);

/// Mixin selected again after the plan's selection was read (a mod class
/// loaded a config late). Every installed selection becomes unknown.
pub fn revoke() {
    GENERATION.fetch_add(1, Ordering::SeqCst);
}

/// Tests that assert a [`ClinitHooks::Known`] hides nothing hold this, and so
/// does the test that calls [`revoke`]: the generation is process-wide and the
/// test harness runs tests in parallel.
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
    /// The classes whose `<clinit>` the selected plan may change (internal
    /// names), read at `generation`.
    Known {
        owners: BTreeSet<String>,
        generation: u64,
    },
}

impl ClinitHooks {
    /// The selection from Java's selectors: `"?"` alone is unknown; otherwise
    /// each is `owner` (the whole class) or `owner#member` (a member selector
    /// such as `<clinit>`, `<clinit>()V` or `foo(I)V`). The whole class and
    /// `<clinit>` count (module docs); another member does not. A malformed selector makes the whole selection
    /// unknown rather than dropping it.
    pub fn from_selectors<S: AsRef<str>>(selectors: &[S]) -> Self {
        let mut owners = BTreeSet::new();
        for selector in selectors {
            let selector = selector.as_ref();
            let (owner, member) = selector
                .split_once('#')
                .map_or((selector, None), |(owner, member)| (owner, Some(member)));
            if owner.is_empty()
                || owner == "?"
                || owner.contains('.')
                || owner != owner.trim()
                || member.is_some_and(str::is_empty)
            {
                return Self::Unknown;
            }
            let initializer = member.is_none_or(|member| {
                member == "*" || member == "<clinit>" || member.starts_with("<clinit>(")
            });
            if initializer {
                owners.insert(owner.to_owned());
            }
        }
        Self::Known {
            owners,
            generation: GENERATION.load(Ordering::SeqCst),
        }
    }

    /// Whether a static codec constant of `owner` may differ from vanilla's.
    pub fn hides(&self, owner: &str) -> bool {
        match self {
            Self::NotApplicable => false,
            Self::Unknown => true,
            Self::Known { owners, generation } => {
                *generation != GENERATION.load(Ordering::SeqCst) || owners.contains(owner)
            }
        }
    }
}

impl crate::runtime::StdHost {
    /// Install what the selected plan may have changed (module docs). The
    /// HotSpot loader sets [`ClinitHooks::Unknown`] before Mixin selection
    /// runs any plugin, and the selection once it is read.
    pub fn set_clinit_hooks(&mut self, hooks: ClinitHooks) {
        self.clinit_hooks = hooks;
    }

    /// Whether a static codec constant of `owner` may differ from vanilla's,
    /// for a caller that builds the constant itself (the HotSpot bridge's
    /// real DFU codecs and counted-codec names).
    pub fn clinit_hooked(&self, owner: &str) -> bool {
        self.clinit_hooks.hides(owner)
    }
}

/// Whether `descriptor` (a field descriptor) is a codec type the host models
/// for static constants: DFU's `Codec`/`MapCodec` family or the game's
/// `StreamCodec`.
pub(crate) fn is_codec_descriptor(descriptor: &str) -> bool {
    descriptor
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
        // The whole class: an opaque Mixin.
        assert!(hooks.hides("net/fabricmc/fabric/impl/lookup/ApiLookupImpl"));
        // Another member's hook leaves the constants (module docs).
        assert!(!hooks.hides("net/minecraft/core/BlockPos"));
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
        assert!(!is_codec_descriptor(
            "Lnet/minecraft/world/level/block/Block;"
        ));
        assert!(!is_codec_descriptor("I"));
    }
}

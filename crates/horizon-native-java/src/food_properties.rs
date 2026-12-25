//! MC 26.3 `FoodProperties`, `FoodConstants`, `Consumable`, and `Item$Properties#food(...)`
//! exact value helpers and host recording (Wave 2 Lane W2-D).
//!
//! Every arithmetic operation, default constant, record equality, and hash formula is verified
//! directly from `javap -c -p` of `server-26.3.jar` and JDK 25 `ObjectMethods`:
//!
//! * `FoodConstants.saturationByModifier(int nutrition, float saturationModifier)`:
//!   `iload_0; i2f; fload_1; fmul; fconst_2; fmul; freturn` — exact single-precision IEEE-754
//!   `((nutrition as f32) * saturation_modifier) * 2.0_f32`.
//! * `FoodProperties(int nutrition, float saturation, boolean canAlwaysEat)`:
//!   JDK 25 record `equals` compares floats with `Float.compare(a, b) == 0` (`+0.0f != -0.0f`,
//!   all `NaN`s equal) and `hashCode` folds `((Integer.hashCode(n) * 31) + Float.hashCode(s)) * 31
//!   + Boolean.hashCode(c)`.
//! * `Consumable(float consumeSeconds, ItemUseAnimation animation, Holder<SoundEvent> sound,
//!   boolean hasConsumeParticles, List<ConsumeEffect> onConsumeEffects)`:
//!   `DEFAULT_CONSUME_SECONDS = 1.6F`, `consumeTicks() = (int)(consumeSeconds * 20.0F)`,
//!   `shouldEmitParticlesAndSounds(int remaining) = (consumeTicks() - remaining) >
//!   (int)(consumeTicks() * 0.21875F) && remaining % 4 == 0`.
//! * `Item$Properties#food(...)` recording honors Decaf's `counted_numeric_answered` rule: once a
//!   counted numeric or boolean call has answered a neutral value in the session, recorded food /
//!   consumable values are written as unknown (`?`), never as proven numbers, and `uncarried::FOOD`
//!   remains set so declarations keep counting until the loader vocabulary carries food components.

use std::borrow::Cow;

use super::*;

pub const FOOD_PROPERTIES_CLASS: &str = "net/minecraft/world/food/FoodProperties";
pub const FOOD_PROPERTIES_BUILDER_CLASS: &str = "net/minecraft/world/food/FoodProperties$Builder";
pub const FOOD_CONSTANTS_CLASS: &str = "net/minecraft/world/food/FoodConstants";
pub const FOODS_CLASS: &str = "net/minecraft/world/food/Foods";
pub const CONSUMABLE_CLASS: &str = "net/minecraft/world/item/component/Consumable";
pub const CONSUMABLE_BUILDER_CLASS: &str = "net/minecraft/world/item/component/Consumable$Builder";
pub const CONSUMABLES_CLASS: &str = "net/minecraft/world/item/component/Consumables";
pub const ITEM_USE_ANIMATION_CLASS: &str = "net/minecraft/world/item/ItemUseAnimation";
pub const PLAY_SOUND_CONSUME_EFFECT_CLASS: &str =
    "net/minecraft/world/item/consume_effects/PlaySoundConsumeEffect";

pub const FOOD_SETTING: &str = "foodProperties";
pub const CONSUMABLE_SETTING: &str = "consumableProperties";
pub const FOOD_UNKNOWN: &str = "nutrition=?,saturation=?,canAlwaysEat=?";
pub const CONSUMABLE_UNKNOWN: &str =
    "consumeSeconds=?,animation=?,sound=?,hasConsumeParticles=?,effects=?";

/// `Consumable.DEFAULT_CONSUME_SECONDS` (MC 26.3 ConstantValue: `1.6f`).
pub const DEFAULT_CONSUME_SECONDS: f32 = 1.6_f32;
/// `Consumable.CONSUME_EFFECTS_START_FRACTION` (MC 26.3 ConstantValue: `0.21875f`).
const CONSUME_EFFECTS_START_FRACTION: f32 = 0.21875_f32;
/// `Consumable.CONSUME_EFFECTS_INTERVAL` (MC 26.3 ConstantValue: `4`).
const CONSUME_EFFECTS_INTERVAL: i32 = 4;

const FOOD_1_DESC: &str =
    "(Lnet/minecraft/world/food/FoodProperties;)Lnet/minecraft/world/item/Item$Properties;";
const FOOD_2_DESC: &str = "(Lnet/minecraft/world/food/FoodProperties;Lnet/minecraft/world/item/component/Consumable;)Lnet/minecraft/world/item/Item$Properties;";

/// All 40 vanilla `net.minecraft.world.food.Foods` static constants verified from MC 26.3
/// `Foods.<clinit>` (`(field_name, nutrition, saturation_modifier, can_always_eat)`).
pub const VANILLA_FOODS: &[(&str, i32, f32, bool)] = &[
    ("APPLE", 4, 0.3_f32, false),
    ("BAKED_POTATO", 5, 0.6_f32, false),
    ("BEEF", 3, 0.3_f32, false),
    ("BEETROOT", 1, 0.6_f32, false),
    ("BEETROOT_SOUP", 6, 0.6_f32, false),
    ("BREAD", 5, 0.6_f32, false),
    ("CARROT", 3, 0.6_f32, false),
    ("CHICKEN", 2, 0.3_f32, false),
    ("CHORUS_FRUIT", 4, 0.3_f32, true),
    ("COD", 2, 0.1_f32, false),
    ("COOKED_BEEF", 8, 0.8_f32, false),
    ("COOKED_CHICKEN", 6, 0.6_f32, false),
    ("COOKED_COD", 5, 0.6_f32, false),
    ("COOKED_MUTTON", 6, 0.8_f32, false),
    ("COOKED_PORKCHOP", 8, 0.8_f32, false),
    ("COOKED_RABBIT", 5, 0.6_f32, false),
    ("COOKED_SALMON", 6, 0.8_f32, false),
    ("COOKIE", 2, 0.1_f32, false),
    ("DRIED_KELP", 1, 0.3_f32, false),
    ("ENCHANTED_GOLDEN_APPLE", 4, 1.2_f32, true),
    ("GOLDEN_APPLE", 4, 1.2_f32, true),
    ("GOLDEN_CARROT", 6, 1.2_f32, false),
    ("HONEY_BOTTLE", 6, 0.1_f32, true),
    ("MELON_SLICE", 2, 0.3_f32, false),
    ("MUSHROOM_STEW", 6, 0.6_f32, false),
    ("MUTTON", 2, 0.3_f32, false),
    ("POISONOUS_POTATO", 2, 0.3_f32, false),
    ("PORKCHOP", 3, 0.3_f32, false),
    ("POTATO", 1, 0.3_f32, false),
    ("PUFFERFISH", 1, 0.1_f32, false),
    ("PUMPKIN_PIE", 8, 0.3_f32, false),
    ("RABBIT", 3, 0.3_f32, false),
    ("RABBIT_STEW", 10, 0.6_f32, false),
    ("ROTTEN_FLESH", 4, 0.1_f32, false),
    ("SALMON", 2, 0.1_f32, false),
    ("SPIDER_EYE", 2, 0.8_f32, false),
    ("SUSPICIOUS_STEW", 6, 0.6_f32, true),
    ("SWEET_BERRIES", 2, 0.1_f32, false),
    ("GLOW_BERRIES", 2, 0.1_f32, false),
    ("TROPICAL_FISH", 1, 0.1_f32, false),
];

/// Look up a vanilla `Foods.<NAME>` entry `(nutrition, saturation_modifier, can_always_eat)`.
pub fn vanilla_food(field: &str) -> Option<(i32, f32, bool)> {
    VANILLA_FOODS
        .iter()
        .find(|&&(name, _, _, _)| name == field)
        .map(|&(_, nutrition, modifier, always)| (nutrition, modifier, always))
}

/// Vanilla `DataComponents.<NAME>` registry id (`"minecraft:food"`, `"minecraft:consumable"`, …)
/// if `value` is a modeled vanilla `DataComponentType`.
#[doc(hidden)]
pub fn vanilla_data_component_id(value: &Value) -> Option<&str> {
    game_object::handle_key(value)?.strip_prefix("game/data-component-type/")
}

/// Registered sound event id (e.g. `"minecraft:entity.generic.eat"`) if `value` is a modeled
/// `Holder$Reference` for a sound event.
#[doc(hidden)]
pub fn sound_holder_id(value: &Value) -> Option<String> {
    host_registry_holder::registered_id(value)
}

/// Exact MC 26.3 `FoodConstants.saturationByModifier(int, float)`:
/// `iload_0; i2f; fload_1; fmul; fconst_2; fmul; freturn`.
#[inline]
pub fn saturation_by_modifier(nutrition: i32, saturation_modifier: f32) -> f32 {
    ((nutrition as f32) * saturation_modifier) * 2.0_f32
}

/// Exact JDK 25 `Float.compare(a, b) == 0` semantics used by `Record.equals`:
/// `+0.0f != -0.0f`, and all `NaN` bit patterns compare equal.
#[inline]
pub fn java_float_eq(a: f32, b: f32) -> bool {
    (a.is_nan() && b.is_nan()) || (!a.is_nan() && !b.is_nan() && a.to_bits() == b.to_bits())
}

/// Exact JDK 25 `Float.hashCode(f)` (`Float.floatToIntBits(f)`):
/// canonicalizes every `NaN` to `0x7fc00000`, preserves `-0.0f` as `0x80000000`.
#[inline]
pub fn java_float_hash(value: f32) -> i32 {
    if value.is_nan() {
        0x7fc0_0000_u32 as i32
    } else {
        value.to_bits() as i32
    }
}

/// Exact JDK 25 `Boolean.hashCode(b)`: `1231` for `true`, `1237` for `false`.
#[inline]
pub fn java_bool_hash(value: bool) -> i32 {
    if value { 1231 } else { 1237 }
}

/// Exact JDK 25 `FoodProperties.hashCode()` from `ObjectMethods.bootstrap`:
/// `((Integer.hashCode(nutrition) * 31) + Float.hashCode(saturation)) * 31 + Boolean.hashCode(canAlwaysEat)`.
#[inline]
pub fn food_properties_hash(nutrition: i32, saturation: f32, can_always_eat: bool) -> i32 {
    nutrition
        .wrapping_mul(31)
        .wrapping_add(java_float_hash(saturation))
        .wrapping_mul(31)
        .wrapping_add(java_bool_hash(can_always_eat))
}

/// Exact MC 26.3 `Consumable.consumeTicks()`: `(int)(this.consumeSeconds * 20.0F)`.
/// Rust `f32 as i32` saturates `NaN -> 0`, `>= i32::MAX -> i32::MAX`, `<= i32::MIN -> i32::MIN`,
/// matching JVM `f2i`.
#[inline]
pub fn consumable_ticks(consume_seconds: f32) -> i32 {
    (consume_seconds * 20.0_f32) as i32
}

/// Exact MC 26.3 `Consumable.shouldEmitParticlesAndSounds(int remainingTicks)`:
/// `(consumeTicks() - remainingTicks) > (int)(consumeTicks() * 0.21875F) && remainingTicks % 4 == 0`.
#[inline]
pub fn consumable_should_emit_particles_and_sounds(
    consume_seconds: f32,
    remaining_ticks: i32,
) -> bool {
    let total = consumable_ticks(consume_seconds);
    let elapsed = total.wrapping_sub(remaining_ticks);
    let threshold = ((total as f32) * CONSUME_EFFECTS_START_FRACTION) as i32;
    elapsed > threshold && remaining_ticks % CONSUME_EFFECTS_INTERVAL == 0
}

/// Exact JDK 25 `Consumable.hashCode()` from `ObjectMethods.bootstrap`, given the precomputed
/// `Objects.hashCode(...)` results of its three reference components in declaration order.
#[inline]
pub fn consumable_hash(
    consume_seconds: f32,
    animation_hash: i32,
    sound_hash: i32,
    has_consume_particles: bool,
    on_consume_effects_hash: i32,
) -> i32 {
    java_float_hash(consume_seconds)
        .wrapping_mul(31)
        .wrapping_add(animation_hash)
        .wrapping_mul(31)
        .wrapping_add(sound_hash)
        .wrapping_mul(31)
        .wrapping_add(java_bool_hash(has_consume_particles))
        .wrapping_mul(31)
        .wrapping_add(on_consume_effects_hash)
}

/// Exact `FoodProperties` record components read from a verified JVM-owned `FoodProperties`.
#[derive(Debug, Clone, Copy)]
pub struct FoodPropertiesRecord {
    pub nutrition: i32,
    pub saturation: f32,
    pub can_always_eat: bool,
}

impl FoodPropertiesRecord {
    pub fn equals(&self, other: &Self) -> bool {
        self.nutrition == other.nutrition
            && java_float_eq(self.saturation, other.saturation)
            && self.can_always_eat == other.can_always_eat
    }

    pub fn hash_code(&self) -> i32 {
        food_properties_hash(self.nutrition, self.saturation, self.can_always_eat)
    }

    pub fn format_recorded(&self) -> String {
        format!(
            "nutrition={},saturation=0x{:08x},canAlwaysEat={}",
            self.nutrition,
            self.saturation.to_bits(),
            self.can_always_eat
        )
    }
}

/// Snapshot of a verified JVM-owned `Consumable` record for recording on `Item$Properties`.
#[derive(Debug, Clone)]
pub struct ConsumableSummary {
    pub consume_seconds: f32,
    pub animation: Option<String>,
    pub sound: Option<String>,
    pub has_consume_particles: bool,
    pub effect_count: Option<usize>,
}

impl ConsumableSummary {
    /// Exact MC 26.3 `Consumables.DEFAULT_FOOD` summary.
    pub fn default_food() -> Self {
        Self {
            consume_seconds: DEFAULT_CONSUME_SECONDS,
            animation: Some("EAT".to_owned()),
            sound: Some("minecraft:entity.generic.eat".to_owned()),
            has_consume_particles: true,
            effect_count: Some(0),
        }
    }

    pub fn format_recorded(&self) -> String {
        let animation = self.animation.as_deref().unwrap_or("?");
        let sound = self.sound.as_deref().unwrap_or("?");
        let effects = self
            .effect_count
            .map_or_else(|| "?".to_owned(), |n| n.to_string());
        format!(
            "consumeSeconds=0x{:08x},animation={animation},sound={sound},hasConsumeParticles={},effects={effects}",
            self.consume_seconds.to_bits(),
            self.has_consume_particles
        )
    }
}

/// Static host calls owned by this module (`FoodConstants.saturationByModifier`).
pub(crate) fn static_call(r: &MethodRef, args: &[Value]) -> Option<Result<Value, NativeError>> {
    if r.owner == FOOD_CONSTANTS_CLASS
        && r.name == "saturationByModifier"
        && r.descriptor == "(IF)F"
    {
        let (Some(n), Some(m)) = (args.first(), args.get(1)) else {
            return None;
        };
        let nutrition = match expect_int(r, n) {
            Ok(v) => v,
            Err(e) => return Some(Err(e)),
        };
        let modifier = match expect_float(r, m) {
            Ok(v) => v as f32,
            Err(e) => return Some(Err(e)),
        };
        return Some(Ok(Value::Float(f64::from(saturation_by_modifier(
            nutrition, modifier,
        )))));
    }
    None
}

impl StdHost {
    /// Whether a counted numeric or boolean call has already answered a neutral primitive in this
    /// session (`docs/hotspot/README.md`). On HotSpot, numeric builder arguments recorded after
    /// this becomes `true` have no bytecode proof and must be recorded as unknown (`?`).
    #[doc(hidden)]
    pub fn counted_numeric_answered(&self) -> bool {
        self.counted_numeric_answered
    }

    /// Count a food/consumable/Item$Properties call that cannot be answered (e.g. a selected
    /// game-target Mixin names a class whose 26.3 bytecode the model stands for). Reached
    /// builders are invalidated (`counted_call_reached`) so no partial state leaks as known.
    #[doc(hidden)]
    pub fn count_food_call(
        &mut self,
        r: &MethodRef,
        receiver: Option<&Value>,
        args: &[Value],
    ) -> Result<Value, NativeError> {
        self.record(r, receiver, args);
        for value in receiver.into_iter().chain(args) {
            self.counted_call_reached(value);
        }
        self.unknown_host_call(r)
    }

    /// Record verified `FoodProperties` (and optional `Consumable`) metadata onto a tracked
    /// `Item$Properties` builder via `food(FoodProperties)` or `food(FoodProperties, Consumable)`.
    ///
    /// * Honors `counted_numeric_answered`: if a counted numeric/boolean call has already answered
    ///   in this session, records [`FOOD_UNKNOWN`] / [`CONSUMABLE_UNKNOWN`] instead of unproven
    ///   numbers.
    /// * Marks `uncarried::FOOD` so inferred item declarations still count until the loader
    ///   vocabulary carries `minecraft:food` / `minecraft:consumable`.
    /// * Returns `None` if `r` is not a recognized `Item$Properties#food` call or `receiver` is
    ///   not a tracked `Item$Properties` builder (leaving untracked builders to the normal counted
    ///   fallback).
    #[doc(hidden)]
    pub fn record_item_food_properties(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        food: Option<FoodPropertiesRecord>,
        consumable: Option<&ConsumableSummary>,
    ) -> Option<Result<Value, NativeError>> {
        if r.owner != ITEM_PROPERTIES_CLASS
            || r.name != "food"
            || !matches!(r.descriptor.as_str(), FOOD_1_DESC | FOOD_2_DESC)
        {
            return None;
        }
        let marker = jar_object::object_key(receiver)?;
        if !self.item_property_builders.contains_key(marker) {
            return None;
        }
        let food_text = if self.counted_numeric_answered {
            FOOD_UNKNOWN.to_owned()
        } else {
            match food {
                Some(fp) => fp.format_recorded(),
                None => FOOD_UNKNOWN.to_owned(),
            }
        };
        let consumable_text = if self.counted_numeric_answered {
            CONSUMABLE_UNKNOWN.to_owned()
        } else {
            match consumable {
                Some(c) => c.format_recorded(),
                None => CONSUMABLE_UNKNOWN.to_owned(),
            }
        };
        let writes: Vec<(Cow<'static, str>, String)> = vec![
            (FOOD_SETTING.into(), food_text),
            (CONSUMABLE_SETTING.into(), consumable_text),
        ];
        let effect = SetterEffect::Writes { writes, unknown: 0 };
        self.record(r, Some(receiver), &[]);
        Some(
            self.apply_builder_effect(true, marker, effect, uncarried::FOOD, r)
                .map(|()| receiver.clone()),
        )
    }

    /// Record a verified `FoodProperties` or `Consumable` written directly through
    /// `Item$Properties#component(DataComponents.FOOD|CONSUMABLE, value)`.
    #[doc(hidden)]
    pub fn record_item_food_component(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        component_id: &str,
        food: Option<FoodPropertiesRecord>,
        consumable: Option<&ConsumableSummary>,
    ) -> Option<Result<Value, NativeError>> {
        if r.owner != ITEM_PROPERTIES_CLASS
            || r.name != "component"
            || r.descriptor
                != "(Lnet/minecraft/core/component/DataComponentType;Ljava/lang/Object;)Lnet/minecraft/world/item/Item$Properties;"
        {
            return None;
        }
        let marker = jar_object::object_key(receiver)?;
        if !self.item_property_builders.contains_key(marker) {
            return None;
        }
        let (setting, text) = match component_id {
            "minecraft:food" => {
                let text = if self.counted_numeric_answered {
                    FOOD_UNKNOWN.to_owned()
                } else {
                    food.map_or_else(|| FOOD_UNKNOWN.to_owned(), |fp| fp.format_recorded())
                };
                (FOOD_SETTING, text)
            }
            "minecraft:consumable" => {
                let text = if self.counted_numeric_answered {
                    CONSUMABLE_UNKNOWN.to_owned()
                } else {
                    consumable.map_or_else(
                        || CONSUMABLE_UNKNOWN.to_owned(),
                        ConsumableSummary::format_recorded,
                    )
                };
                (CONSUMABLE_SETTING, text)
            }
            _ => return None,
        };
        let effect = SetterEffect::Writes {
            writes: vec![(setting.into(), text)],
            unknown: 0,
        };
        self.record(r, Some(receiver), &[]);
        Some(
            self.apply_builder_effect(true, marker, effect, uncarried::FOOD, r)
                .map(|()| receiver.clone()),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn method(owner: &str, name: &str, descriptor: &str) -> MethodRef {
        MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        }
    }

    #[test]
    fn saturation_by_modifier_matches_jdk25_ieee754_float_math() {
        // Exact single-precision rounding: (float)3 * 0.3f * 2.0f = 0x3fe66667 (1.8000001f),
        // NOT f64-rounded 0x3fe66666 (1.8f).
        assert_eq!(saturation_by_modifier(3, 0.3_f32).to_bits(), 0x3fe6_6667);
        assert_eq!(saturation_by_modifier(4, 0.3_f32).to_bits(), 0x4019_999a);
        // i2f rounds 16_777_217 -> 16_777_216.0f before multiplying.
        assert_eq!(
            saturation_by_modifier(16_777_217, 0.3_f32).to_bits(),
            0x4b19_999a
        );
        assert!(saturation_by_modifier(0, f32::NAN).is_nan());
        assert!(saturation_by_modifier(0, f32::INFINITY).is_nan());
        // Signed zero: 0.0f * -0.0f * 2.0f = -0.0f.
        assert_eq!(saturation_by_modifier(0, -0.0_f32).to_bits(), 0x8000_0000);
        // Via Host::invoke.
        let mut host = StdHost::new();
        let r = method(FOOD_CONSTANTS_CLASS, "saturationByModifier", "(IF)F");
        let answer = host
            .invoke(&r, &[Value::Int(3), Value::Float(f64::from(0.3_f32))])
            .unwrap();
        let Value::Float(v) = answer else {
            panic!("expected Float, got {answer:?}");
        };
        assert_eq!((v as f32).to_bits(), 0x3fe6_6667);
        assert_eq!(host.unknown_host_call_count(), 0);
    }

    #[test]
    fn food_properties_record_equals_and_hash_code_match_jdk25() {
        // Pinned against JDK 25 `ObjectMethods.bootstrap` output.
        assert_eq!(food_properties_hash(0, 0.0_f32, false), 1237);
        assert_eq!(food_properties_hash(0, -0.0_f32, false), -2_147_482_411);
        assert_eq!(food_properties_hash(4, 2.4_f32, false), -1_021_727_361);
        assert_eq!(food_properties_hash(4, 2.4_f32, true), -1_021_727_367);
        assert_eq!(food_properties_hash(6, f32::NAN, false), 2_017_467_227);
        assert_eq!(
            food_properties_hash(6, f32::from_bits(0x7fc0_0001), false),
            2_017_467_227
        );
        assert_eq!(
            food_properties_hash(i32::MAX, f32::INFINITY, true),
            -260_046_578
        );
        assert_eq!(
            food_properties_hash(-5, f32::NEG_INFINITY, false),
            -260_050_416
        );
        // Float.compare(a, b) == 0: +0.0f != -0.0f, distinct NaN payloads ARE equal.
        let pos_zero = FoodPropertiesRecord {
            nutrition: 0,
            saturation: 0.0_f32,
            can_always_eat: false,
        };
        let neg_zero = FoodPropertiesRecord {
            nutrition: 0,
            saturation: -0.0_f32,
            can_always_eat: false,
        };
        assert!(!pos_zero.equals(&neg_zero));
        let nan1 = FoodPropertiesRecord {
            nutrition: 6,
            saturation: f32::NAN,
            can_always_eat: false,
        };
        let nan2 = FoodPropertiesRecord {
            nutrition: 6,
            saturation: f32::from_bits(0x7fc0_0001),
            can_always_eat: false,
        };
        assert!(nan1.equals(&nan2));
    }

    #[test]
    fn consumable_ticks_and_emit_particles_match_26_3_bytecode() {
        assert_eq!(consumable_ticks(1.6_f32), 32);
        assert_eq!(consumable_ticks(0.8_f32), 16);
        assert_eq!(consumable_ticks(0.0_f32), 0);
        assert_eq!(consumable_ticks(f32::NAN), 0);
        assert_eq!(consumable_ticks(f32::INFINITY), i32::MAX);
        assert_eq!(consumable_ticks(f32::NEG_INFINITY), i32::MIN);
        // 32 * 0.21875 = 7.0 -> elapsed > 7 means remaining < 25, and remaining % 4 == 0.
        assert!(!consumable_should_emit_particles_and_sounds(1.6_f32, 28));
        assert!(!consumable_should_emit_particles_and_sounds(1.6_f32, 25));
        assert!(consumable_should_emit_particles_and_sounds(1.6_f32, 24));
        assert!(!consumable_should_emit_particles_and_sounds(1.6_f32, 23));
        assert!(consumable_should_emit_particles_and_sounds(1.6_f32, 20));
        assert!(consumable_should_emit_particles_and_sounds(1.6_f32, 0));
    }

    #[test]
    fn vanilla_foods_table_has_all_40_constants() {
        assert_eq!(VANILLA_FOODS.len(), 40);
        assert_eq!(vanilla_food("APPLE"), Some((4, 0.3_f32, false)));
        assert_eq!(
            vanilla_food("ENCHANTED_GOLDEN_APPLE"),
            Some((4, 1.2_f32, true))
        );
        assert_eq!(vanilla_food("HONEY_BOTTLE"), Some((6, 0.1_f32, true)));
        assert_eq!(vanilla_food("RABBIT_STEW"), Some((10, 0.6_f32, false)));
        assert_eq!(vanilla_food("SUSPICIOUS_STEW"), Some((6, 0.6_f32, true)));
        assert_eq!(vanilla_food("NONEXISTENT"), None);
    }

    #[test]
    fn record_item_food_properties_respects_counted_numeric_answered() {
        let mut host = StdHost::with_counted_history();
        let props = jar_object::handle(format!("{ITEM_PROPERTIES_CLASS}#01"));
        host.invoke_instance(&method(ITEM_PROPERTIES_CLASS, "<init>", "()V"), &props, &[])
            .unwrap();
        let marker = jar_object::object_key(&props).unwrap();
        let food_call = method(ITEM_PROPERTIES_CLASS, "food", FOOD_1_DESC);
        let fp = FoodPropertiesRecord {
            nutrition: 6,
            saturation: saturation_by_modifier(6, 0.8_f32),
            can_always_eat: true,
        };
        let default_c = ConsumableSummary::default_food();
        // Before any counted numeric call: exact values recorded, uncarried::FOOD set, 0 counts.
        let res = host
            .record_item_food_properties(&food_call, &props, Some(fp), Some(&default_c))
            .unwrap()
            .unwrap();
        assert_eq!(res, props);
        assert_eq!(host.unknown_host_call_count(), 0);
        let row = &host.item_property_builders[marker];
        assert_eq!(
            row.get(FOOD_SETTING).map(String::as_str),
            Some("nutrition=6,saturation=0x4119999a,canAlwaysEat=true")
        );
        assert_eq!(
            row.get(CONSUMABLE_SETTING).map(String::as_str),
            Some(
                "consumeSeconds=0x3fcccccd,animation=EAT,sound=minecraft:entity.generic.eat,hasConsumeParticles=true,effects=0"
            )
        );
        assert_eq!(row.uncarried(), uncarried::FOOD);
        assert!(item_declaration_properties(row).is_empty());

        // After a counted numeric call: unproven numbers MUST be recorded as `?`.
        let _ = host
            .unknown_host_call(&method("demo/Unknown", "number", "()I"))
            .unwrap();
        assert!(host.counted_numeric_answered());
        let res = host
            .record_item_food_properties(&food_call, &props, Some(fp), Some(&default_c))
            .unwrap()
            .unwrap();
        assert_eq!(res, props);
        let row = &host.item_property_builders[marker];
        assert_eq!(
            row.get(FOOD_SETTING).map(String::as_str),
            Some(FOOD_UNKNOWN)
        );
        assert_eq!(
            row.get(CONSUMABLE_SETTING).map(String::as_str),
            Some(CONSUMABLE_UNKNOWN)
        );
        assert_eq!(row.uncarried(), uncarried::FOOD);
    }

    #[test]
    fn count_food_call_invalidates_reached_item_properties_builder() {
        let mut host = StdHost::with_counted_history();
        host.emit_unknown_value_markers = true;
        let props = jar_object::handle(format!("{ITEM_PROPERTIES_CLASS}#01"));
        host.invoke_instance(&method(ITEM_PROPERTIES_CLASS, "<init>", "()V"), &props, &[])
            .unwrap();
        let marker = jar_object::object_key(&props).unwrap();
        let stacks = method(
            ITEM_PROPERTIES_CLASS,
            "stacksTo",
            "(I)Lnet/minecraft/world/item/Item$Properties;",
        );
        host.invoke_instance(&stacks, &props, &[Value::Int(16)])
            .unwrap();
        assert!(!host.item_property_builders[marker].unknown(facet::MAX_STACK_SIZE));

        let food_call = method(ITEM_PROPERTIES_CLASS, "food", FOOD_1_DESC);
        let counted = host.count_food_call(&food_call, Some(&props), &[]).unwrap();
        assert_eq!(unknown_value_call(&counted), Some(food_call.clone()));
        assert_eq!(host.counted_unknown_method_calls(&food_call), 1);
        assert!(host.item_property_builders[marker].unknown(facet::ALL));
    }
}

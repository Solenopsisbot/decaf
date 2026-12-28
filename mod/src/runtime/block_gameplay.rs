//! The settings of a block's `BlockBehaviour$Properties` that the game asks a block state for, as
//! the values Sunrise's block declaration takes: map color, sounds, light, piston reaction, note
//! block instrument, lava ignition and replaceability.
//!
//! MC 26.3 (javap). `BlockStateBase.<init>` reads each of these fields of the builder once per
//! state and keeps the answer: `lightEmission` applied to the state (24..38), `ignitedByLava`
//! (62..68), `pushReaction` (80..86), `mapColor` applied to the state (89..107), `instrument`
//! (200..206) and `replaceable` (209..215). One getter returns each. The sounds are the exception:
//! `BlockBehaviour.<init>` keeps the `SoundType`, and `getSoundType(BlockState)` returns it, which
//! a block's class may override (of vanilla's only `DecoratedPotBlock` does).
//!
//! So a setting a builder was given as a constant, or never given, is one value for every state,
//! and the declaration states it. Sunrise reads the declared value where the game reads the
//! state's: `map_color_at` on maps, `note_block_instrument` under a note block, `lava_flammable`,
//! the piston's push facts, the block's sound row and its light row. Its exported tables give all
//! 35,723 states of the real 26.3 game the same values as the game's own getters.
//!
//! `lightLevel` always takes a function; one whose whole body is a constant is a constant too
//! ([`StdHost::constant_light`]).
//!
//! What is not known keeps the registration's omission count: a function of the state
//! (`mapColor(Function)`, any other `lightLevel`), a dye, a mod's own `SoundType`, a counted read's
//! placeholder, a copy of a block the host cannot read, a field written directly, a NeoForge
//! surface, and a value the launch's Mixins may change on its way ([`StdHost::block_setting_kept`]).
use std::collections::BTreeMap;

use serde_json::{Map, json};

use crate::runtime::block_map_color::{
    BEHAVIOUR, BLOCK_CTOR, HOLDER_CTOR, STATE, STATE_BASE, STATE_CTOR, STATE_HOLDER,
};
use crate::runtime::builder_settings::BuilderSettings;
use crate::runtime::{
    BLOCK_CLASS, BLOCK_PROPERTIES_CLASS, BLOCK_PROPERTIES_DESC, GameMixins, Host, HostKind,
    MethodRef, StdHost, Value, block_map_color, bootstrap_constants, builder_row_mut,
    callback_marker, expect_ref, game_enum_constants, jar_object, vanilla_block_use_methods,
};

/// `SoundType` constant and the vanilla block of 26.3 whose states all have it, from a boot of the
/// real game. `TWISTING_VINES` and the two `DECORATED_POT` constants have none.
const SOUND_BLOCKS: &str = crate::runtime::vendored_sound_blocks_26_3_tsv::VENDORED_DATA;
const INSTRUMENT: &str = "net/minecraft/world/level/block/state/properties/NoteBlockInstrument";
const SOUND_GETTER: &str = "(Lnet/minecraft/world/level/block/state/BlockState;)Lnet/minecraft/world/level/block/SoundType;";

/// The vanilla block whose sounds are `SoundType.<name>`.
pub(crate) fn sound_block(name: &str) -> Option<&'static str> {
    SOUND_BLOCKS
        .lines()
        .filter_map(|line| line.split_once('\t'))
        .find_map(|(constant, block)| (constant == name).then_some(block))
}

/// One setting a declaration states.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Setting {
    MapColor,
    Sound,
    PushReaction,
    Light,
    Instrument,
    IgnitedByLava,
    Replaceable,
}

impl Setting {
    pub const ALL: [Self; 7] = [
        Self::MapColor,
        Self::Sound,
        Self::PushReaction,
        Self::Light,
        Self::Instrument,
        Self::IgnitedByLava,
        Self::Replaceable,
    ];

    /// The builder method that sets it, its name among `uncarried::BLOCK_KEYS`.
    pub(crate) fn setter(self) -> &'static str {
        match self {
            Self::MapColor => "mapColor",
            Self::Sound => "sound",
            Self::PushReaction => "pushReaction",
            Self::Light => "lightLevel",
            Self::Instrument => "instrument",
            Self::IgnitedByLava => "ignitedByLava",
            Self::Replaceable => "replaceable",
        }
    }

    pub(crate) fn of_setter(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|setting| setting.setter() == name)
    }

    /// Its key in a declaration's properties and in a content file.
    pub(crate) fn property(self) -> &'static str {
        match self {
            Self::MapColor => block_map_color::PROPERTY,
            Self::Sound => "sounds",
            Self::PushReaction => "push_reaction",
            Self::Light => "light",
            Self::Instrument => "instrument",
            Self::IgnitedByLava => "ignited_by_lava",
            Self::Replaceable => "replaceable",
        }
    }

    /// The builder field that holds it.
    fn field(self) -> (&'static str, &'static str) {
        match self {
            Self::MapColor => ("mapColor", "Ljava/util/function/Function;"),
            Self::Sound => ("soundType", "Lnet/minecraft/world/level/block/SoundType;"),
            Self::PushReaction => (
                "pushReaction",
                "Lnet/minecraft/world/level/material/PushReaction;",
            ),
            Self::Light => ("lightEmission", "Ljava/util/function/ToIntFunction;"),
            Self::Instrument => (
                "instrument",
                "Lnet/minecraft/world/level/block/state/properties/NoteBlockInstrument;",
            ),
            Self::IgnitedByLava => ("ignitedByLava", "Z"),
            Self::Replaceable => ("replaceable", "Z"),
        }
    }

    /// The setting whose builder field `field` names, with HotSpot's `:` before the descriptor or
    /// without. The owner is not compared: a subclass or a Mixin names it through its own class.
    pub(crate) fn of_field(field: &MethodRef) -> Option<Self> {
        let descriptor = field.descriptor.as_str();
        let descriptor = descriptor.strip_prefix(':').unwrap_or(descriptor);
        Self::ALL
            .into_iter()
            .find(|setting| setting.field() == (field.name.as_str(), descriptor))
    }

    /// The class and field that keep it after construction, and the getter that returns it.
    fn kept_in(self) -> (&'static str, &'static str, &'static str, MethodName) {
        match self {
            Self::MapColor => (
                STATE_BASE,
                "mapColor",
                "Lnet/minecraft/world/level/material/MapColor;",
                ("getMapColor", block_map_color::GET_MAP_COLOR),
            ),
            Self::Sound => (
                BEHAVIOUR,
                "soundType",
                "Lnet/minecraft/world/level/block/SoundType;",
                (
                    "getSoundType",
                    "()Lnet/minecraft/world/level/block/SoundType;",
                ),
            ),
            Self::PushReaction => (
                STATE_BASE,
                "pushReaction",
                "Lnet/minecraft/world/level/material/PushReaction;",
                (
                    "getPistonPushReaction",
                    "()Lnet/minecraft/world/level/material/PushReaction;",
                ),
            ),
            Self::Light => (
                STATE_BASE,
                "lightEmission",
                "I",
                ("getLightEmission", "()I"),
            ),
            Self::Instrument => (
                STATE_BASE,
                "instrument",
                "Lnet/minecraft/world/level/block/state/properties/NoteBlockInstrument;",
                (
                    "instrument",
                    "()Lnet/minecraft/world/level/block/state/properties/NoteBlockInstrument;",
                ),
            ),
            Self::IgnitedByLava => (STATE_BASE, "ignitedByLava", "Z", ("ignitedByLava", "()Z")),
            Self::Replaceable => (STATE_BASE, "replaceable", "Z", ("canBeReplaced", "()Z")),
        }
    }
}

type MethodName = (&'static str, &'static str);

const BUDDING_AMETHYST: &str = "net/minecraft/world/level/block/BuddingAmethystBlock";
/// Fabric Carpet 26.3+v260915's Mixin on `BlockStateBase`. Its one handler answers `PUSH_PULL` at
/// the head of `getPistonPushReaction` when the rule `movableAmethyst` is on and the state's block
/// is a [`BUDDING_AMETHYST`], and leaves every other call alone. It adds nothing else.
const MOVABLE_AMETHYST: (&str, &str) = (
    "carpet/mixins/BlockBehaviourBlockStateBase_mixin",
    "1c929db9026cbc26fd393eb8dc820b27a55db2e42dc79c306dd8d5ea1f949672",
);

/// What a builder's record knows of each [`Setting`]; `None` is not known.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Recorded {
    pub(crate) map_color: Option<u8>,
    /// The vanilla block whose sounds they are.
    pub(crate) sound: Option<&'static str>,
    pub(crate) push_reaction: Option<&'static str>,
    pub(crate) light: Option<u8>,
    pub(crate) instrument: Option<&'static str>,
    pub(crate) ignited_by_lava: Option<bool>,
    pub(crate) replaceable: Option<bool>,
    /// Whether `forceSolidOn()` is known to have been called on it, or on a block it copies.
    pub(crate) forced_solid: bool,
}

impl Default for Recorded {
    /// What `new BlockBehaviour$Properties()` holds.
    fn default() -> Self {
        Self::OF
    }
}

impl Recorded {
    /// `BlockBehaviour$Properties.<init>`: `MapColor.NONE` and 0 for every state,
    /// `SoundType.STONE`, `PushReaction.PUSH_PULL`, `NoteBlockInstrument.HARP`, and both flags
    /// `false`.
    pub(crate) const OF: Self = Self {
        map_color: Some(0),
        sound: Some("minecraft:stone"),
        push_reaction: Some("PUSH_PULL"),
        light: Some(0),
        instrument: Some("HARP"),
        ignited_by_lava: Some(false),
        replaceable: Some(false),
        forced_solid: false,
    };

    pub(crate) const UNKNOWN: Self = Self {
        map_color: None,
        sound: None,
        push_reaction: None,
        light: None,
        instrument: None,
        ignited_by_lava: None,
        replaceable: None,
        forced_solid: false,
    };

    /// The value of `setting` as a declaration's property.
    pub(crate) fn text(&self, setting: Setting) -> Option<String> {
        match setting {
            Setting::MapColor => self.map_color.map(|id| id.to_string()),
            Setting::Sound => self.sound.map(str::to_owned),
            Setting::PushReaction => self.push_reaction.map(str::to_owned),
            Setting::Light => self.light.map(|level| level.to_string()),
            Setting::Instrument => self.instrument.map(str::to_owned),
            Setting::IgnitedByLava => self.ignited_by_lava.map(|flag| flag.to_string()),
            Setting::Replaceable => self.replaceable.map(|flag| flag.to_string()),
        }
    }

    /// Take `setting` from `other`.
    fn take(&mut self, setting: Setting, other: &Self) {
        match setting {
            Setting::MapColor => self.map_color = other.map_color,
            Setting::Sound => self.sound = other.sound,
            Setting::PushReaction => self.push_reaction = other.push_reaction,
            Setting::Light => self.light = other.light,
            Setting::Instrument => self.instrument = other.instrument,
            Setting::IgnitedByLava => self.ignited_by_lava = other.ignited_by_lava,
            Setting::Replaceable => self.replaceable = other.replaceable,
        }
    }
}

/// The constant of `class` that `value` is.
fn enum_constant(class: &str, value: &Value) -> Option<&'static str> {
    let name = expect_ref(value)?
        .strip_prefix("enum/")?
        .strip_prefix(class)?
        .strip_prefix('/')?;
    let names = if class == bootstrap_constants::PUSH_REACTION {
        bootstrap_constants::PUSH_REACTION_CONSTANTS
    } else {
        game_enum_constants(class)?
    };
    names.iter().copied().find(|known| *known == name)
}

/// What `setter` leaves of the setting it writes, when it is one: [`Recorded::UNKNOWN`]'s value
/// for an argument that proves none.
fn written(setter: &MethodRef, args: &[Value]) -> Option<(Setting, Recorded)> {
    let setting = Setting::of_setter(&setter.name)?;
    let mut value = Recorded::UNKNOWN;
    let params = setter
        .descriptor
        .strip_prefix('(')?
        .strip_suffix(BLOCK_PROPERTIES_DESC)?
        .strip_suffix(')')?;
    match (setting, params, args) {
        (Setting::MapColor, ..) => value.map_color = block_map_color::constant(setter, args),
        (Setting::Sound, "Lnet/minecraft/world/level/block/SoundType;", [Value::Host(handle)])
            if handle.kind() == HostKind::SoundType && handle.canonical() =>
        {
            value.sound = sound_block(handle.key());
        }
        (
            Setting::PushReaction,
            "Lnet/minecraft/world/level/material/PushReaction;",
            [reaction],
        ) => {
            value.push_reaction = enum_constant(bootstrap_constants::PUSH_REACTION, reaction);
        }
        (
            Setting::Instrument,
            "Lnet/minecraft/world/level/block/state/properties/NoteBlockInstrument;",
            [instrument],
        ) => value.instrument = enum_constant(INSTRUMENT, instrument),
        (Setting::IgnitedByLava, "", []) => value.ignited_by_lava = Some(true),
        (Setting::Replaceable, "", []) => value.replaceable = Some(true),
        _ => {}
    }
    Some((setting, value))
}

impl StdHost {
    /// Note what the builder method `setter` left of the [`Setting`] it writes on the tracked
    /// block builder `marker`. Any other method changes nothing here. A NeoForge surface proves
    /// no value: a block class may answer each of them there (`IBlockExtension`).
    pub(crate) fn note_block_setting(&mut self, marker: &str, setter: &MethodRef, args: &[Value]) {
        if setter.owner != BLOCK_PROPERTIES_CLASS {
            return;
        }
        if setter.name == "forceSolidOn" && args.is_empty() {
            if self
                .block_property_builders
                .get(marker)
                .is_some_and(|row| !row.gameplay.forced_solid)
                && let Some(row) = builder_row_mut(&mut self.block_property_builders, marker)
            {
                row.gameplay.forced_solid = true;
            }
            return;
        }
        let Some((setting, mut value)) = written(setter, args) else {
            return;
        };
        if setting == Setting::Light {
            value.light = self.constant_light(args);
        }
        if self.is_neoforge_game_classes() {
            value = Recorded::UNKNOWN;
        }
        self.record_block_setting(marker, setting, &value);
    }

    /// Whether no Mixin of the pack targets the mod class `class`, so that its methods are its
    /// jar's. The gate for game classes does not list Mixins on a mod's class: the launch's own
    /// answers do ([`Self::launch_mixin_decisions`]), or the pack map where there is no launch.
    pub(crate) fn mod_class_unmixed(&self, class: &str) -> bool {
        self.pack_mixin_configs(class).is_empty()
            && match self.launch_mixin_decisions() {
                Some(launch) => launch.complete(class) && launch.mixins_targeting(class).is_empty(),
                None => matches!(self.game_mixins(), GameMixins::Absent),
            }
    }

    /// The light of every state when the function `lightLevel` was given is a lambda whose whole
    /// body returns one constant, 0 to 15 (`state -> 15`). One that reads the state, captures a
    /// value, or stands in a class a Mixin of the pack targets gives none.
    fn constant_light(&self, args: &[Value]) -> Option<u8> {
        const SAM: &str = "java/util/function/ToIntFunction";
        const BODY: &str = "(Lnet/minecraft/world/level/block/state/BlockState;)I";
        let [function] = args else {
            return None;
        };
        let lambda = callback_marker::lambda_of(function)?;
        let target = &lambda.target;
        if lambda.sam != SAM || !lambda.captures.is_empty() || target.descriptor != BODY {
            return None;
        }
        let file = self.linked_classes.get(&target.owner)?;
        if !self.mod_class_unmixed(&target.owner) {
            return None;
        }
        let method = file.method(&target.name, BODY)?;
        let level = match *method.code.as_deref()? {
            // iconst_0 to iconst_5, then ireturn.
            [constant @ 0x03..=0x08, 0xac] => constant - 0x03,
            // bipush, then ireturn.
            [0x10, level, 0xac] => level,
            _ => return None,
        };
        (method.is_static() && level <= 15).then_some(level)
    }

    /// Record `setting` of `marker`'s builder as `value` has it. A call that changes nothing
    /// leaves the record shared.
    fn record_block_setting(&mut self, marker: &str, setting: Setting, value: &Recorded) {
        if self
            .block_property_builders
            .get(marker)
            .is_some_and(|row| row.gameplay.text(setting) != value.text(setting))
            && let Some(row) = builder_row_mut(&mut self.block_property_builders, marker)
        {
            row.gameplay.take(setting, value);
        }
    }

    /// Forget the setting of the builder `receiver` whose field `field` is: the host does not
    /// read what was written. A later proven setter makes it known again. A block already built
    /// keeps what its constructor read.
    pub(crate) fn forget_written_block_setting(&mut self, receiver: &Value, field: &MethodRef) {
        if let Some(setting) = Setting::of_field(field)
            && let Some(marker) = expect_ref(receiver).cloned()
        {
            self.record_block_setting(&marker, setting, &Recorded::UNKNOWN);
        }
    }

    /// [`Self::forget_written_block_setting`] for a write whose builder is not known. The records
    /// do not tell a builder from a block that is not registered yet, so both lose it.
    pub(crate) fn forget_every_written_block_setting(&mut self, field: &MethodRef) {
        let Some(setting) = Setting::of_field(field) else {
            return;
        };
        for row in self.block_property_builders.values_mut() {
            if row.gameplay.text(setting).is_some() {
                std::sync::Arc::make_mut(row)
                    .gameplay
                    .take(setting, &Recorded::UNKNOWN);
            }
        }
    }

    /// Forget the sound of the builders among `args` when the counted constructor of the vanilla
    /// block class `owner`, or one it calls, writes its type's sound to the builder it was handed
    /// (26.3 javap: every `invokevirtual BlockBehaviour$Properties.sound` in a constructor). A
    /// later block of the same builder has that sound.
    pub(crate) fn forget_constructor_sound(&mut self, owner: &str, args: &[Value]) {
        const WRITERS: [&str; 9] = [
            "BasePressurePlateBlock",
            "ButtonBlock",
            "CeilingHangingSignBlock",
            "DoorBlock",
            "FenceGateBlock",
            "StandingSignBlock",
            "TrapDoorBlock",
            "WallHangingSignBlock",
            "WallSignBlock",
        ];
        let writes = WRITERS.iter().any(|name| {
            let writer = format!("net/minecraft/world/level/block/{name}");
            vanilla_block_use_methods::extends(owner, &writer)
        });
        if writes {
            for marker in args.iter().filter_map(expect_ref) {
                self.record_block_setting(marker, Setting::Sound, &Recorded::UNKNOWN);
            }
        }
    }

    /// Whether every state of a block has the `setting` its builder's record holds, as far as the
    /// launch's Mixins go.
    ///
    /// `BlockBehaviour.<init>` stores the builder in `properties` (110) and `BlockStateBase.<init>`
    /// reads it back (18). So no selected Mixin may have code in or in place of a constructor of
    /// these classes or the getter, nor open one of the fields for a later store. Another handler
    /// on these classes changes nothing here.
    ///
    /// `false` while the selection is pending, incomplete or changed since it was read. What
    /// reflection in a handler's unfollowed code does stays unproven (`game_mixin_gate.rs`, R1).
    pub fn block_setting_kept(&self, setting: Setting) -> bool {
        // Counted per block instead ([`Self::pushed_as_stated`]).
        let none = |mixin: &str| {
            setting == Setting::PushReaction
                && mixin == MOVABLE_AMETHYST.0
                && self.movable_amethyst()
        };
        let (keeper, kept, kept_descriptor, (getter, returns)) = setting.kept_in();
        let (field, descriptor) = setting.field();
        !self.is_neoforge_game_classes()
            && [
                (STATE_BASE, "<init>", STATE_CTOR),
                (STATE, "<init>", STATE_CTOR),
                (STATE_HOLDER, "<init>", HOLDER_CTOR),
                (BLOCK_CLASS, "<init>", BLOCK_CTOR),
                (BEHAVIOUR, "<init>", BLOCK_CTOR),
                (STATE_BASE, getter, returns),
                // A method merged into a subclass overrides the base's; one merged into the
                // superclass is refused as well.
                (STATE, getter, returns),
                (STATE_HOLDER, getter, returns),
            ]
            .iter()
            .all(|(owner, name, descriptor)| {
                self.game_method_untouched(owner, name, descriptor, &none)
            })
            && [
                (keeper, kept, kept_descriptor),
                (BEHAVIOUR, "properties", BLOCK_PROPERTIES_DESC),
                (BLOCK_PROPERTIES_CLASS, field, descriptor),
            ]
            .iter()
            .all(|(owner, name, descriptor)| self.game_field_untouched(owner, name, descriptor))
            && self.game_initializers_leave(keeper, kept, kept_descriptor)
            && (setting != Setting::Sound
                || [BLOCK_CLASS, BEHAVIOUR].iter().all(|owner| {
                    self.game_method_untouched(owner, "getSoundType", SOUND_GETTER, &none)
                }))
    }

    /// Whether the launch has [`MOVABLE_AMETHYST`], by content.
    fn movable_amethyst(&self) -> bool {
        crate::runtime::graph_mixins::digest(MOVABLE_AMETHYST.1)
            .is_some_and(|digest| self.launch_mixin_is(MOVABLE_AMETHYST.0, &digest))
    }

    /// Whether pistons move a state of `block` by the reaction it stores, as far as
    /// [`MOVABLE_AMETHYST`] goes: that handler reads the block's class alone.
    fn pushed_as_stated(&self, block: &Value) -> bool {
        !self.movable_amethyst() || self.descends_from(block, &[BUDDING_AMETHYST]) == Some(false)
    }

    /// Whether the class of the object `value` is one of `ancestors` or extends one: `None` when a
    /// class on the way to the game's was not read, or a game class is not a block's of the table.
    pub(crate) fn descends_from(&self, value: &Value, ancestors: &[&str]) -> Option<bool> {
        let vanilla = |class: &str| class.starts_with("net/minecraft/");
        let mut class = jar_object::value_marker_class(value)?;
        for _ in 0..64 {
            if ancestors.contains(&class) {
                return Some(true);
            }
            if !vanilla(class) {
                class = &self.linked_classes.get(class)?.super_name;
                continue;
            }
            // The game extends no mod's class.
            if class == BLOCK_CLASS || !ancestors.iter().any(|class| vanilla(class)) {
                return Some(false);
            }
            class = vanilla_block_use_methods::superclass(class)?;
        }
        None
    }

    /// Whether `block`'s class leaves `getSoundType(BlockState)` to `BlockBehaviour`, which
    /// returns the builder's: `Some(false)` when a class of its chain declares its own, `None`
    /// when a class of it was not read or may be changed.
    fn inherits_sound_type(&self, block: &Value) -> Option<bool> {
        let mut class = jar_object::value_marker_class(block)?;
        for _ in 0..64 {
            if class == BLOCK_CLASS {
                return Some(true);
            }
            if let Some(parent) = vanilla_block_use_methods::superclass(class) {
                if class == "net/minecraft/world/level/block/DecoratedPotBlock" {
                    return Some(false);
                }
                if !self.game_method_untouched(class, "getSoundType", SOUND_GETTER, &|_| false) {
                    return None;
                }
                class = parent;
                continue;
            }
            let file = self.linked_classes.get(class)?;
            if file
                .method("getSoundType", SOUND_GETTER)
                .is_some_and(|method| !method.is_static())
            {
                return Some(false);
            }
            if !self.mod_class_unmixed(class) {
                return None;
            }
            class = &file.super_name;
        }
        None
    }

    /// Write out each [`Setting`] `block` is known to have, whether its builder was given it or
    /// not: a declaration's template would lend its own for one left out.
    pub(crate) fn declare_block_settings(
        &self,
        block: &Value,
        builder: &BuilderSettings,
        properties: &mut BTreeMap<String, String>,
    ) {
        for setting in Setting::ALL {
            if let Some(value) = builder.gameplay.text(setting)
                && (setting != Setting::Sound || self.inherits_sound_type(block) == Some(true))
                && (setting != Setting::PushReaction || self.pushed_as_stated(block))
                && self.block_setting_kept(setting)
            {
                properties.insert(setting.property().to_owned(), value);
            }
        }
    }

    /// Whether the declaration `properties` of `block` leaves out the setting the builder method
    /// `setter` sets. `requested`: the builder was given it, or the template lends one.
    ///
    /// A setting nobody asked for is left out too when the record does not know it, or the class
    /// answers its own sounds. One no Mixin lets the host state is only counted when asked for,
    /// and nothing more is counted on a NeoForge surface, where no value is ever proven.
    pub(crate) fn omits_block_setting(
        &self,
        block: &Value,
        builder: &BuilderSettings,
        properties: &BTreeMap<String, String>,
        setter: &str,
        requested: bool,
    ) -> bool {
        let Some(setting) = Setting::of_setter(setter) else {
            return requested;
        };
        !properties.contains_key(setting.property())
            && (requested
                || !self.is_neoforge_game_classes()
                    && (builder.gameplay.text(setting).is_none()
                        || setting == Setting::Sound
                            && self.inherits_sound_type(block) == Some(false)))
    }

    /// The part of `declared` the launch still lets a game be given: a selection that changed
    /// after the registrations leaves none of it proven.
    pub fn declarable_gameplay(&self, declared: &Gameplay) -> Gameplay {
        let mut kept = declared.clone();
        for setting in Setting::ALL {
            if !self.block_setting_kept(setting) {
                kept.clear(setting);
            }
        }
        kept
    }
}

/// The [`Setting`]s of a declared block, in the content vocabulary. `None` leaves the template's.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Gameplay {
    /// A `MapColor` id, 0 to 61.
    pub map_color: Option<u8>,
    /// A vanilla block whose sounds the block uses.
    pub sounds: Option<String>,
    /// A `PushReaction` constant's name.
    pub push_reaction: Option<String>,
    /// 0 to 15.
    pub light: Option<u8>,
    /// A `NoteBlockInstrument` constant's name.
    pub instrument: Option<String>,
    pub ignited_by_lava: Option<bool>,
    pub replaceable: Option<bool>,
}

impl Gameplay {
    pub(crate) fn from_properties(properties: &BTreeMap<String, String>) -> Self {
        let text = |setting: Setting| properties.get(setting.property()).cloned();
        let number = |setting, top| text(setting)?.parse().ok().filter(|n: &u8| *n <= top);
        Self {
            map_color: number(Setting::MapColor, block_map_color::LAST_ID),
            sounds: text(Setting::Sound),
            push_reaction: text(Setting::PushReaction),
            light: number(Setting::Light, 15),
            instrument: text(Setting::Instrument),
            ignited_by_lava: text(Setting::IgnitedByLava).and_then(|flag| flag.parse().ok()),
            replaceable: text(Setting::Replaceable).and_then(|flag| flag.parse().ok()),
        }
    }

    /// Add the settings to a content file's `properties` (`sunrise-mod-package`'s
    /// `BlockProperties`).
    pub(crate) fn write_json(&self, properties: &mut Map<String, serde_json::Value>) {
        for (setting, value) in [
            (Setting::MapColor, self.map_color.map(|id| json!(id))),
            (Setting::Sound, self.sounds.as_ref().map(|id| json!(id))),
            (
                Setting::PushReaction,
                self.push_reaction.as_ref().map(|name| json!(name)),
            ),
            (Setting::Light, self.light.map(|level| json!(level))),
            (
                Setting::Instrument,
                self.instrument.as_ref().map(|name| json!(name)),
            ),
            (
                Setting::IgnitedByLava,
                self.ignited_by_lava.map(|flag| json!(flag)),
            ),
            (
                Setting::Replaceable,
                self.replaceable.map(|flag| json!(flag)),
            ),
        ] {
            if let Some(value) = value {
                properties.insert(setting.property().to_owned(), value);
            }
        }
    }

    fn clear(&mut self, setting: Setting) {
        match setting {
            Setting::MapColor => self.map_color = None,
            Setting::Sound => self.sounds = None,
            Setting::PushReaction => self.push_reaction = None,
            Setting::Light => self.light = None,
            Setting::Instrument => self.instrument = None,
            Setting::IgnitedByLava => self.ignited_by_lava = None,
            Setting::Replaceable => self.replaceable = None,
        }
    }
}

/// A declaration's properties: `rows`, and the value `of()` gives each [`Setting`], the occlusion
/// and the spawn rule not among them.
#[cfg(test)]
pub(crate) fn beside_defaults<'a>(
    rows: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> BTreeMap<String, String> {
    let mut properties: BTreeMap<String, String> = Setting::ALL
        .into_iter()
        .map(|setting| {
            let value = Recorded::OF.text(setting).unwrap();
            (setting.property().to_owned(), value)
        })
        .collect();
    let (rule, default) = crate::runtime::hotspot_api::blocks::doors::SPAWN_RULE;
    properties.insert(rule.to_owned(), default.to_owned());
    properties.insert("occludes".to_owned(), "true".to_owned());
    properties.extend(
        rows.into_iter()
            .map(|(name, value)| (name.to_owned(), value.to_owned())),
    );
    properties
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::block_map_color::tests::{
        block_of, builder, color, properties, register, selection, set,
    };
    use crate::runtime::builder_settings::uncarried;
    use crate::runtime::content::{ContentDeclaration, declarations};
    use crate::runtime::mixin_handlers::testing::javac;
    use crate::runtime::{ClassFile, HostRef, LaunchMixinDecisions, RegistryDeclaration, Selection};

    /// `new Block(builder)`, of exactly that class.
    fn block(host: &mut StdHost, builder: &Value, id: &str, serial: usize) -> Value {
        block_of(host, builder, BLOCK_CLASS, id, serial)
    }

    const SOUND: &str = "Lnet/minecraft/world/level/block/SoundType;";
    const PUSH: &str = "Lnet/minecraft/world/level/material/PushReaction;";
    const NOTE: &str = "Lnet/minecraft/world/level/block/state/properties/NoteBlockInstrument;";
    const MAP_COLOR: &str = "Lnet/minecraft/world/level/material/MapColor;";
    const LIGHT: &str = "Ljava/util/function/ToIntFunction;";

    fn sound(name: &str) -> Value {
        Value::Host(HostRef::new(HostKind::SoundType, name))
    }

    fn constant(descriptor: &str, name: &str) -> Value {
        let class = descriptor.trim_start_matches('L').trim_end_matches(';');
        Value::Ref(Some(format!("enum/{class}/{name}")))
    }

    fn key(setting: Setting) -> &'static str {
        uncarried::BLOCK_KEYS
            .iter()
            .find(|(setter, _)| *setter == setting.setter())
            .unwrap()
            .1
    }

    /// The settings the first registration states, and the keys it was counted under.
    fn stated(host: &StdHost) -> (BTreeMap<&'static str, String>, Vec<String>) {
        let Some(RegistryDeclaration::Block { properties, .. }) =
            &host.registrations()[0].declaration
        else {
            panic!("no typed declaration");
        };
        let stated = Setting::ALL
            .into_iter()
            .filter_map(|setting| {
                let key = setting.property();
                Some((key, properties.get(key)?.clone()))
            })
            .collect();
        let counted = host
            .unknown_host_calls()
            .into_iter()
            .map(|(key, count)| {
                assert_eq!(count, 1, "{key}");
                key
            })
            .collect();
        (stated, counted)
    }

    fn values(rows: [&str; 7]) -> BTreeMap<&'static str, String> {
        Setting::ALL
            .into_iter()
            .map(Setting::property)
            .zip(rows.map(str::to_owned))
            .collect()
    }

    const OF: [&str; 7] = [
        "0",
        "minecraft:stone",
        "PUSH_PULL",
        "0",
        "HARP",
        "false",
        "false",
    ];

    /// Each setting's proven call.
    fn proven() -> [(&'static str, &'static str, Vec<Value>); 6] {
        [
            ("mapColor", MAP_COLOR, vec![color("WOOD")]),
            ("sound", SOUND, vec![sound("CHERRY_WOOD")]),
            ("pushReaction", PUSH, vec![constant(PUSH, "POPPED")]),
            ("instrument", NOTE, vec![constant(NOTE, "COW_BELL")]),
            ("ignitedByLava", "", vec![]),
            ("replaceable", "", vec![]),
        ]
    }

    #[test]
    fn every_captured_sound_but_three_has_a_vanilla_block() {
        let without: std::collections::BTreeSet<_> = crate::runtime::vendored_sound_types_26_3_tsv::VENDORED_DATA
            .lines()
            .filter(|name| sound_block(name).is_none())
            .collect();
        assert_eq!(
            without.into_iter().collect::<Vec<_>>(),
            ["DECORATED_POT", "DECORATED_POT_CRACKED", "TWISTING_VINES"]
        );
        for line in SOUND_BLOCKS.lines() {
            let (name, block) = line.split_once('\t').unwrap();
            assert!(bootstrap_constants::captured_sound(name), "{name}");
            assert!(block.starts_with("minecraft:"), "{block}");
        }
        assert_eq!(sound_block(""), None);
    }

    /// Constants are stated on both roads to a game, and none of them is counted.
    #[test]
    fn constant_settings_are_declared_and_not_counted() {
        let mut host = StdHost::new();
        let props = builder(&mut host);
        for (name, params, args) in proven() {
            set(&mut host, &props, name, params, &args);
        }
        let built = block(&mut host, &props, "plain", 1);
        register(&mut host, "plain", &built);
        let expected = [
            "13",
            "minecraft:cherry_planks",
            "POPPED",
            "0",
            "COW_BELL",
            "true",
            "true",
        ];
        assert_eq!(stated(&host), (values(expected), vec![]));

        let declared = declarations(host.registrations());
        let [ContentDeclaration::Block(block)] = &declared[..] else {
            panic!("{declared:?}");
        };
        let whole = Gameplay {
            map_color: Some(13),
            sounds: Some("minecraft:cherry_planks".into()),
            push_reaction: Some("POPPED".into()),
            light: Some(0),
            instrument: Some("COW_BELL".into()),
            ignited_by_lava: Some(true),
            replaceable: Some(true),
        };
        assert_eq!(block.gameplay, whole);
        assert_eq!(host.declarable_gameplay(&block.gameplay), whole);
        let file = declared[0].file_json();
        for (key, value) in [
            ("map_color", json!(13)),
            ("sounds", json!("minecraft:cherry_planks")),
            ("push_reaction", json!("POPPED")),
            ("light", json!(0)),
            ("instrument", json!("COW_BELL")),
            ("ignited_by_lava", json!(true)),
            ("replaceable", json!(true)),
        ] {
            assert_eq!(file["properties"][key], value, "{key}");
        }
    }

    /// The stone template has another map color and instrument than `of()`.
    #[test]
    fn a_setting_never_given_is_declared_as_the_builders_default() {
        let mut host = StdHost::new();
        let props = builder(&mut host);
        let built = block(&mut host, &props, "plain", 1);
        register(&mut host, "plain", &built);
        assert_eq!(stated(&host), (values(OF), vec![]));
    }

    /// An argument that proves nothing replaces a proven one, and only its own setting is counted.
    #[test]
    fn an_unproven_setting_is_left_out_and_counted() {
        let function = Value::Host(HostRef::new(HostKind::Callback, "demo/function"));
        let object =
            |class: &str| Value::Host(HostRef::new(HostKind::JarObject, format!("{class}#01")));
        for (setting, params, args) in [
            (Setting::Light, LIGHT, vec![function]),
            (Setting::Sound, SOUND, vec![object("demo/OwnSound")]),
            (Setting::Sound, SOUND, vec![sound("TWISTING_VINES")]),
            (Setting::PushReaction, PUSH, vec![object("demo/Reaction")]),
            (Setting::PushReaction, PUSH, vec![constant(PUSH, "OWN")]),
            (Setting::Instrument, NOTE, vec![object("demo/Instrument")]),
            (Setting::Instrument, NOTE, vec![constant(PUSH, "PUSH")]),
        ] {
            let mut host = StdHost::new();
            let props = builder(&mut host);
            for (name, params, args) in proven() {
                if name == setting.setter() {
                    set(&mut host, &props, name, params, &args);
                }
            }
            set(&mut host, &props, setting.setter(), params, &args);
            let built = block(&mut host, &props, "plain", 1);
            register(&mut host, "plain", &built);
            let mut expected = values(OF);
            expected.remove(setting.property());
            assert_eq!(
                stated(&host),
                (expected, vec![key(setting).to_owned()]),
                "{setting:?} {args:?}"
            );
        }
    }

    fn launch_with(host: &mut StdHost, row: &str) {
        host.set_launch_mixin_decisions(LaunchMixinDecisions::parse(&[row.to_owned()]).unwrap());
    }

    /// The launch's Mixins on a mod's block class may give it a `getSoundType` of its own.
    #[test]
    fn a_mixin_on_the_mods_own_class_withholds_its_sounds() {
        let Some(classes) = sources(&[(
            "demo/Quiet",
            "public class Quiet extends net.minecraft.world.level.block.Block {}".into(),
        )]) else {
            return;
        };
        for (row, known) in [
            ("demo.OtherMixin\t1\tdemo.Other", true),
            ("demo.QuietMixin\t1\tdemo.Quiet", false),
            ("demo.QuietMixin\t0\tdemo.Quiet", false),
            ("?\tdemo.Quiet", false),
            ("*\tglobal", false),
        ] {
            let mut host = StdHost::new();
            host.link_classes("fixture", [classes["demo/Quiet"].clone()])
                .unwrap();
            launch_with(&mut host, row);
            own_class(&mut host, "demo/Quiet", true);
            let (stated, counted) = stated(&host);
            assert_eq!(stated.contains_key("sounds"), known, "{row}");
            assert_eq!(
                counted.contains(&key(Setting::Sound).to_owned()),
                !known,
                "{row}"
            );
        }
    }

    /// `state -> 15` is one value for every state. A body that does anything else is not.
    #[test]
    fn a_constant_light_function_is_declared() {
        let state = "net.minecraft.world.level.block.state.BlockState";
        let bodies = [
            ("dark", "return 0;", Some("0")),
            ("dim", "return 5;", Some("5")),
            ("full", "return 15;", Some("15")),
            ("over", "return 16;", None),
            ("under", "return -1;", None),
            ("reads", "return s.hashCode();", None),
            ("branches", "return s == null ? 0 : 15;", None),
        ];
        let methods: String = bodies
            .iter()
            .map(|(name, body, _)| format!("static int {name}({state} s) {{ {body} }} "))
            .collect();
        let classes = [
            (
                "demo/Lights",
                format!("public class Lights {{ {methods} }}"),
            ),
            (
                "demo/Mixed",
                format!("public class Mixed {{ static int full({state} s) {{ return 15; }} }}"),
            ),
        ];
        let Some(classes) = sources(&classes) else {
            return;
        };
        let light = |owner: &str, method: &str, captures: &str, link: bool| {
            let mut host = StdHost::new();
            launch_with(&mut host, "demo.LampMixin\t1\tdemo.Mixed");
            if link {
                host.link_classes("fixture", [classes[owner].clone()])
                    .unwrap();
            }
            let props = builder(&mut host);
            let function = callback_marker::lambda_from_text(
                "demo/Lights#<clinit>",
                0,
                "java/util/function/ToIntFunction",
                &format!("{owner}#{method}(Lnet/minecraft/world/level/block/state/BlockState;)I"),
                captures,
            );
            set(&mut host, &props, "lightLevel", LIGHT, &[function]);
            let built = block(&mut host, &props, "lamp", 1);
            register(&mut host, "lamp", &built);
            let (stated, counted) = stated(&host);
            let light = stated.get("light").cloned();
            let expected: Vec<String> = light
                .is_none()
                .then(|| key(Setting::Light).to_owned())
                .into_iter()
                .collect();
            assert_eq!(counted, expected, "{owner} {method}");
            light
        };
        for (method, _, expected) in bodies {
            assert_eq!(
                light("demo/Lights", method, "", true).as_deref(),
                expected,
                "{method}"
            );
        }
        assert_eq!(light("demo/Lights", "full", "i1", true), None);
        assert_eq!(light("demo/Lights", "full", "", false), None);
        assert_eq!(light("demo/Mixed", "full", "", true), None);
    }

    /// Two setters the host does not model may have written any of them.
    #[test]
    fn a_setter_the_host_does_not_model_leaves_every_setting_counted() {
        let mut host = StdHost::new();
        let props = builder(&mut host);
        set(&mut host, &props, "setFlammable", "", &[]);
        for (name, params, args) in [
            ("noCollision", "", vec![]),
            ("strength", "F", vec![Value::Float(1.0)]),
            ("friction", "F", vec![Value::Float(0.6)]),
            ("requiresCorrectToolForDrops", "", vec![]),
            ("ignitedByLava", "", vec![]),
        ] {
            set(&mut host, &props, name, params, &args);
        }
        let built = block(&mut host, &props, "plain", 1);
        register(&mut host, "plain", &built);
        let (stated, counted) = stated(&host);
        assert_eq!(
            stated,
            BTreeMap::from([("ignited_by_lava", "true".to_owned())])
        );
        let mut expected: Vec<_> = Setting::ALL
            .into_iter()
            .filter(|setting| *setting != Setting::IgnitedByLava)
            .map(|setting| key(setting).to_owned())
            // The template collides; this block does not.
            .chain([crate::runtime::holder_blocks::BEHAVIOUR.to_owned()])
            .collect();
        expected.sort();
        assert_eq!(counted, expected);
    }

    /// A NeoForge block class may answer each of them itself: nothing is stated there, and only
    /// what the builder was given is counted, as before.
    #[test]
    fn a_neoforge_surface_states_nothing() {
        let mut host = StdHost::new();
        host.set_neoforge_game_classes_if_unset(true);
        let props = builder(&mut host);
        set(&mut host, &props, "ignitedByLava", "", &[]);
        let built = block(&mut host, &props, "plain", 1);
        register(&mut host, "plain", &built);
        assert_eq!(
            stated(&host),
            (
                BTreeMap::new(),
                vec![key(Setting::IgnitedByLava).to_owned()]
            )
        );
    }

    /// A copy has its source's settings when the source is known, else none.
    #[test]
    fn a_copy_declares_its_known_sources_settings() {
        const COPIED: &str = "Lnet/minecraft/world/level/block/state/BlockBehaviour;";
        for (source, expected) in [
            (
                "netherite_block",
                Some([
                    "29",
                    "minecraft:netherite_block",
                    "PUSH_PULL",
                    "0",
                    "HARP",
                    "false",
                    "false",
                ]),
            ),
            (
                "stone",
                Some([
                    "11",
                    "minecraft:stone",
                    "PUSH_PULL",
                    "0",
                    "BASEDRUM",
                    "false",
                    "false",
                ]),
            ),
            (
                "bamboo_door",
                Some([
                    "18",
                    "minecraft:bamboo_door",
                    "POPPED",
                    "0",
                    "BASS",
                    "true",
                    "false",
                ]),
            ),
            (
                "warped_door",
                Some([
                    "56",
                    "minecraft:warped_door",
                    "POPPED",
                    "0",
                    "BASS",
                    "false",
                    "false",
                ]),
            ),
            (
                "iron_door",
                Some([
                    "6",
                    "minecraft:iron_door",
                    "POPPED",
                    "0",
                    "HARP",
                    "false",
                    "false",
                ]),
            ),
            ("cobblestone", None),
        ] {
            for factory in ["ofFullCopy", "ofLegacyCopy"] {
                let mut host = StdHost::new();
                let original =
                    crate::runtime::game_object::server_value(format!("game/block/minecraft:{source}"));
                let props = host
                    .invoke(&properties(factory, COPIED), &[original])
                    .unwrap();
                for (name, params, args) in [
                    ("noCollision", "", vec![]),
                    ("strength", "F", vec![Value::Float(1.0)]),
                    ("friction", "F", vec![Value::Float(0.6)]),
                    ("requiresCorrectToolForDrops", "", vec![]),
                ] {
                    set(&mut host, &props, name, params, &args);
                }
                let built = block(&mut host, &props, "copy", 1);
                register(&mut host, "copy", &built);
                let (stated, counted) = stated(&host);
                match expected {
                    Some(expected) => {
                        // The template collides; this block does not.
                        let behaviour = crate::runtime::holder_blocks::BEHAVIOUR.to_owned();
                        let all = (values(expected), vec![behaviour]);
                        assert_eq!((stated, counted), all, "{source}");
                    }
                    None => {
                        assert!(stated.is_empty(), "{source}: {stated:?}");
                        // Beside those and the collision, each other setting the copy reads.
                        let copied = uncarried::copied(factory).count_ones() as usize;
                        assert_eq!(counted.len(), Setting::ALL.len() + 1 + copied, "{source}");
                    }
                }
            }
        }
    }

    /// A direct write of a builder's field forgets that setting alone, until its setter runs.
    #[test]
    fn a_written_field_forgets_its_setting() {
        for setting in Setting::ALL {
            let (name, descriptor) = setting.field();
            let field = MethodRef {
                owner: BLOCK_PROPERTIES_CLASS.into(),
                name: name.into(),
                descriptor: format!(":{descriptor}"),
            };
            for known in [true, false] {
                let mut host = StdHost::new();
                let props = builder(&mut host);
                let built = block(&mut host, &props, "built", 1);
                if known {
                    assert!(!host.forget_written_builder_field(&props, &field, Some(true)));
                } else {
                    host.forget_unidentified_builder_field(&field);
                }
                let row = |value: &Value| {
                    host.block_property_builders[expect_ref(value).unwrap()].gameplay
                };
                let mut lost = Recorded::OF;
                lost.take(setting, &Recorded::UNKNOWN);
                assert_eq!(row(&props), lost, "{setting:?}");
                // A block already built keeps its own when the written builder is known.
                assert_eq!(row(&built), if known { Recorded::OF } else { lost });
            }
        }
    }

    fn sources(classes: &[(&str, String)]) -> Option<BTreeMap<String, ClassFile>> {
        let stubs = [
            (
                "net/minecraft/world/level/block/SoundType",
                "public class SoundType {}",
            ),
            (
                "net/minecraft/world/level/block/state/BlockState",
                "public class BlockState {}",
            ),
            (
                "net/minecraft/world/level/block/Block",
                "public class Block { protected SoundType getSoundType(net.minecraft.world.level.block.state.BlockState s) { return null; } }",
            ),
        ];
        let files: Vec<(String, String)> = stubs
            .into_iter()
            .map(|(class, body)| (class, body.to_owned()))
            .chain(classes.iter().map(|(class, body)| (*class, body.clone())))
            .map(|(class, body)| {
                let package = class.rsplit_once('/').unwrap().0.replace('/', ".");
                (
                    format!("{class}.java"),
                    format!("package {package}; {body}"),
                )
            })
            .collect();
        let files: Vec<(&str, &str)> = files
            .iter()
            .map(|(path, body)| (path.as_str(), body.as_str()))
            .collect();
        Some(
            javac("block-gameplay", &files)?
                .into_iter()
                .map(|(name, bytes)| (name, ClassFile::parse(&bytes).unwrap()))
                .collect(),
        )
    }

    /// `demo:own`, an object of `class`, built with `chain` and registered.
    fn own_class(host: &mut StdHost, class: &str, given: bool) {
        let props = builder(host);
        if given {
            set(host, &props, "sound", SOUND, &[sound("WOOD")]);
        }
        let built = block_of(host, &props, class, "own", 1);
        register(host, "own", &built);
    }

    /// A class that answers its own sounds has none of the builder's, whether that was given one
    /// or not. One the host has not read is only counted for a sound it was given.
    #[test]
    fn a_class_with_its_own_sounds_is_counted() {
        let Some(classes) = sources(&[
            (
                "demo/Quiet",
                "public class Quiet extends net.minecraft.world.level.block.Block { protected int getSoundType() { return 0; } }".into(),
            ),
            (
                "demo/Loud",
                "public class Loud extends Quiet { @Override public net.minecraft.world.level.block.SoundType getSoundType(net.minecraft.world.level.block.state.BlockState s) { return null; } }".into(),
            ),
            ("demo/Louder", "public class Louder extends Loud {}".into()),
        ]) else {
            return;
        };
        for (class, given, inherited, counted) in [
            ("demo/Quiet", true, true, false),
            ("demo/Quiet", false, true, false),
            ("demo/Loud", true, false, true),
            ("demo/Loud", false, false, true),
            ("demo/Louder", true, false, true),
            ("demo/Louder", false, false, true),
            ("demo/Unread", true, false, true),
            ("demo/Unread", false, false, false),
        ] {
            let mut host = StdHost::new();
            host.link_classes(
                "fixture",
                classes
                    .iter()
                    .filter(|(name, _)| name.starts_with("demo/"))
                    .map(|(_, class)| class.clone()),
            )
            .unwrap();
            own_class(&mut host, class, given);
            let (mut stated, keys) = stated(&host);
            let sounds = stated.remove("sounds");
            let expected = if given {
                "minecraft:oak_planks"
            } else {
                "minecraft:stone"
            };
            assert_eq!(
                sounds.as_deref(),
                inherited.then_some(expected),
                "{class} {given}"
            );
            assert_eq!(stated.len(), Setting::ALL.len() - 1);
            let expected: Vec<String> = counted
                .then(|| key(Setting::Sound).to_owned())
                .into_iter()
                .collect();
            assert_eq!(keys, expected, "{class} {given}");
        }
    }

    /// A Mixin on one setting's way to the state withholds that setting alone. One the builder
    /// was given is then counted, and a game started later is given none of what it may change.
    #[test]
    fn a_mixin_withholds_the_setting_it_may_change() {
        let mut mixins = Vec::new();
        let mut cases = Vec::new();
        for setting in Setting::ALL {
            let (keeper, field, descriptor, (getter, returns)) = setting.kept_in();
            let java = |descriptor: &str| match descriptor {
                "I" => "int".to_owned(),
                "Z" => "boolean".to_owned(),
                _ => "Object".to_owned(),
            };
            let _ = (descriptor, returns);
            for (kind, target, body) in [
                (
                    "Cancel",
                    STATE_BASE,
                    format!(
                        "@Inject(method = \"{getter}\", at = @At(\"HEAD\"), cancellable = true) private void h(CallbackInfo ci) {{}}"
                    ),
                ),
                (
                    "Open",
                    keeper,
                    format!(
                        "@Shadow @Final @Mutable private {} {field};",
                        java(descriptor)
                    ),
                ),
            ] {
                // `@Shadow` with an erased type opens no field of that descriptor.
                if kind == "Open" && java(descriptor) == "Object" {
                    continue;
                }
                let name = format!("{kind}{setting:?}");
                mixins.push((
                    format!("demo/{name}"),
                    format!(
                        "import org.spongepowered.asm.mixin.*; \
                         import org.spongepowered.asm.mixin.injection.*; \
                         import org.spongepowered.asm.mixin.injection.callback.*; \
                         @Mixin(targets = \"{}\") public abstract class {name} {{ {body} }}",
                        target.replace('/', ".")
                    ),
                ));
                cases.push((setting, name, target));
            }
        }
        let owned: Vec<(&str, String)> = mixins
            .iter()
            .map(|(name, body)| (name.as_str(), body.clone()))
            .collect();
        let Some(classes) = sources(&owned) else {
            return;
        };
        for (setting, name, target) in cases {
            let mut host = StdHost::new();
            let props = builder(&mut host);
            for (name, params, args) in proven() {
                set(&mut host, &props, name, params, &args);
            }
            let built = block(&mut host, &props, "guarded", 1);
            let selected = selection(&classes, &[(&name, target)]);
            host.install_game_mixins(GameMixins::Selected(selected.into()));
            register(&mut host, "guarded", &built);
            let (stated, counted) = stated(&host);
            let left_out: Vec<_> = Setting::ALL
                .into_iter()
                .filter(|setting| !stated.contains_key(setting.property()))
                .collect();
            assert_eq!(left_out, [setting], "{name}");
            // `lightLevel` was not called, so its default is left out without a count.
            let expected: Vec<String> = (setting != Setting::Light)
                .then(|| key(setting).to_owned())
                .into_iter()
                .collect();
            assert_eq!(counted, expected, "{name}");
        }
    }

    /// Carpet's handler, known by its content, answers for budding amethyst alone: every other
    /// block keeps its builder's reaction. Any other file of that name withholds them all.
    #[test]
    fn a_rule_for_budding_amethyst_leaves_other_blocks_their_reaction() {
        let own = |name: &str, base: &str| {
            (
                format!("demo/{name}"),
                format!("public class {name} extends {base} {{}}"),
            )
        };
        let owned = [
            own("Plain", "net.minecraft.world.level.block.Block"),
            own("Budding", BUDDING_AMETHYST.replace('/', ".").as_str()),
            own("Grown", "Budding"),
        ];
        let mut files: Vec<(&str, String)> = owned
            .iter()
            .map(|(name, body)| (name.as_str(), body.clone()))
            .collect();
        files.push((
            BUDDING_AMETHYST,
            "public class BuddingAmethystBlock extends Block {}".into(),
        ));
        let Some(classes) = sources(&files) else {
            return;
        };
        let body = "@Inject(method = \"getPistonPushReaction\", at = @At(\"HEAD\"), cancellable = true) \
                    private void h(CallbackInfo ci) {}";
        let other = "00".repeat(32);
        let (name, read) = MOVABLE_AMETHYST;
        for (class, mixin, digest, kept) in [
            (BLOCK_CLASS, name, read, true),
            ("demo/Plain", name, read, true),
            (
                "net/minecraft/world/level/block/AmethystBlock",
                name,
                read,
                true,
            ),
            ("demo/Budding", name, read, false),
            ("demo/Grown", name, read, false),
            (BUDDING_AMETHYST, name, read, false),
            ("demo/Unread", name, read, false),
            (BLOCK_CLASS, name, other.as_str(), false),
            (BLOCK_CLASS, "demo/Amethyst", read, false),
        ] {
            let mut host = StdHost::new();
            host.link_classes(
                "fixture",
                classes
                    .iter()
                    .filter(|(name, _)| name.starts_with("demo/"))
                    .map(|(_, class)| class.clone()),
            )
            .unwrap();
            let Some(mixins) =
                crate::runtime::item_fuel::tests::one_mixin(mixin, STATE_BASE, body, Some(digest))
            else {
                return;
            };
            let props = builder(&mut host);
            set(
                &mut host,
                &props,
                "pushReaction",
                PUSH,
                &[constant(PUSH, "IMMOVEABLE")],
            );
            let built = block_of(&mut host, &props, class, "own", 1);
            host.install_game_mixins(mixins);
            register(&mut host, "own", &built);
            let (stated, counted) = stated(&host);
            let key = key(Setting::PushReaction).to_owned();
            let reaction = stated.get(Setting::PushReaction.property());
            assert_eq!(
                reaction.map(String::as_str),
                kept.then_some("IMMOVEABLE"),
                "{class} {mixin} {digest}"
            );
            assert_eq!(counted.contains(&key), !kept, "{class} {mixin} {digest}");
        }
    }

    #[test]
    fn a_late_or_unsettled_selection_leaves_nothing_to_declare() {
        let mut host = StdHost::new();
        host.install_game_mixins(GameMixins::Selected(Selection::default().into()));
        let props = builder(&mut host);
        let built = block(&mut host, &props, "plain", 1);
        register(&mut host, "plain", &built);
        let ContentDeclaration::Block(declared) = declarations(host.registrations()).remove(0)
        else {
            panic!("no block");
        };
        assert_eq!(
            host.declarable_gameplay(&declared.gameplay),
            declared.gameplay
        );
        host.note_late_selection();
        assert_eq!(
            host.declarable_gameplay(&declared.gameplay),
            Gameplay::default()
        );
        host.install_game_mixins(GameMixins::Pending);
        assert_eq!(
            host.declarable_gameplay(&declared.gameplay),
            Gameplay::default()
        );
    }
}

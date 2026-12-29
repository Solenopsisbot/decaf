//! The recorded chain of one `Item$Properties` / `BlockBehaviour$Properties` builder (and of the
//! `Item` / `Block` built from it): its modelled settings and the `ResourceKey` its last `setId`
//! stored.
//!
//! Review15 F2: a row used to be a `BTreeMap<String, String>` (one ~540-byte B-tree node for any
//! non-empty map) cloned onto every object built from the builder, plus a separate
//! `property_builder_ids` row per builder and per object, about 1.5 KB per block or item at the
//! peak of a call. A row is now one shared [`Arc<BuilderSettings>`]: a sorted, exactly-sized
//! slice of settings plus the id. A constructor shares its builder's `Arc` instead of copying
//! it; a builder that changes after it built something copies its settings first
//! ([`Arc::make_mut`]), so the object keeps exactly what its constructor read, as the game's
//! constructor reads the builder once.
//!
//! Review16 R1: a record also says which of the values the host answers from it it does not
//! know ([`facet`]): a setter the host does not model, a component written with a value it cannot
//! read, a `ToolMaterial` or `ArmorMaterial` whose durability it does not hold, or the fields
//! `ofLegacyCopy` / `ofFullCopy` copied from a block the host cannot read. A reader that needs
//! such a facet counts instead of answering the default. A known write later clears it, as the
//! game's last write wins.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::Arc;

use crate::runtime::Value;

/// Settings kept per builder. Builders in the wild set a handful; past this a new setting is
/// dropped rather than growing host state, and the call that set it is counted.
pub(crate) const MAX_BUILDER_PROPERTIES: usize = 16;

/// One builder table row (`StdHost::item_property_builders` / `block_property_builders`).
pub(crate) type BuilderRow = Arc<BuilderSettings>;

/// What the host answers from a record, one bit each (review16 R1). Item facets are the data
/// components `recipe_models::prototype_component` answers for a jar item, and what its
/// declaration carries; block facets are the `BlockBehaviour$Properties` fields the collision
/// reader and the declaration read. [`ALL`](facet::ALL) is a setter the host does not model: it
/// may have written any of them.
pub(crate) mod facet {
    pub(crate) const MAX_STACK_SIZE: u32 = 1 << 0;
    pub(crate) const MAX_DAMAGE: u32 = 1 << 1;
    pub(crate) const DAMAGE: u32 = 1 << 2;
    pub(crate) const REPAIR_COST: u32 = 1 << 3;
    pub(crate) const TOOLTIP_DISPLAY: u32 = 1 << 4;
    pub(crate) const CUSTOM_NAME: u32 = 1 << 5;
    pub(crate) const CUSTOM_DATA: u32 = 1 << 6;
    pub(crate) const CUSTOM_MODEL_DATA: u32 = 1 << 7;
    pub(crate) const UNBREAKABLE: u32 = 1 << 8;
    pub(crate) const PROFILE: u32 = 1 << 9;
    pub(crate) const RARITY: u32 = 1 << 10;
    pub(crate) const LORE: u32 = 1 << 11;
    /// Any data component type the jar built (`jar_components.rs`).
    pub(crate) const JAR_COMPONENTS: u32 = 1 << 12;
    /// `Item$Properties.craftingRemainingItem`.
    pub(crate) const CRAFT_REMAINDER: u32 = 1 << 13;
    /// The attribute modifiers `BuilderSettings::item_attributes` holds (`item_attributes.rs`).
    pub(crate) const ATTRIBUTES: u32 = 1 << 14;
    pub(crate) const COLLISION: u32 = 1 << 16;
    pub(crate) const OCCLUSION: u32 = 1 << 17;
    pub(crate) const DESTROY_TIME: u32 = 1 << 18;
    pub(crate) const EXPLOSION_RESISTANCE: u32 = 1 << 19;
    pub(crate) const FRICTION: u32 = 1 << 20;
    pub(crate) const SPEED_FACTOR: u32 = 1 << 21;
    pub(crate) const JUMP_FACTOR: u32 = 1 << 22;
    pub(crate) const RANDOM_TICKS: u32 = 1 << 23;
    pub(crate) const REQUIRES_TOOL: u32 = 1 << 24;
    /// The constant color `BuilderSettings::map_color` holds (`block_map_color.rs`).
    pub(crate) const MAP_COLOR: u32 = 1 << 25;
    /// The block's loot function (`default_drops.rs`). No recorded setting names it, so only
    /// [`ALL`] marks it and nothing clears it again.
    pub(crate) const DROPS: u32 = 1 << 26;
    pub(crate) const ALL: u32 = u32::MAX;

    /// The fields MC 26.3 `ofLegacyCopy` copies from its source block that a reader reads
    /// (javap `putfield`: `destroyTime`, `explosionResistance`, `hasCollision`,
    /// `isRandomlyTicking`, `friction`, `speedFactor`, `canOcclude`,
    /// `requiresCorrectToolForDrops`; the rest, `soundType`, `mapColor`, `lightEmission`, …,
    /// nothing here reads).
    pub(crate) const LEGACY_COPY: u32 = COLLISION
        | OCCLUSION
        | DESTROY_TIME
        | EXPLOSION_RESISTANCE
        | FRICTION
        | SPEED_FACTOR
        | RANDOM_TICKS
        | REQUIRES_TOOL;
    /// `ofFullCopy`: `ofLegacyCopy`, then `jumpFactor` and fields nothing here reads.
    pub(crate) const FULL_COPY: u32 = LEGACY_COPY | JUMP_FACTOR;

    /// The facet a recorded setting holds: written with a known value, it is known again.
    pub(crate) fn of_setting(setting: &str) -> u32 {
        match setting {
            "stacksTo" => MAX_STACK_SIZE,
            "durability" => MAX_DAMAGE,
            "damage" => DAMAGE,
            "rarity" => RARITY,
            "component:minecraft:lore" => LORE,
            "craftingRemainingItem" => CRAFT_REMAINDER,
            "noCollision" => COLLISION,
            "noOcclusion" => OCCLUSION,
            "destroyTime" => DESTROY_TIME,
            "explosionResistance" => EXPLOSION_RESISTANCE,
            "friction" => FRICTION,
            "speedFactor" => SPEED_FACTOR,
            "jumpFactor" => JUMP_FACTOR,
            "randomTicks" => RANDOM_TICKS,
            "requiresCorrectToolForDrops" => REQUIRES_TOOL,
            // A jar component type's own setting: the other jar types stay as they are.
            _ => 0,
        }
    }

    /// The facet a vanilla data component id is, `0` for one no reader answers.
    pub(crate) fn of_component(id: &str) -> u32 {
        match id {
            "minecraft:max_stack_size" => MAX_STACK_SIZE,
            "minecraft:max_damage" => MAX_DAMAGE,
            "minecraft:damage" => DAMAGE,
            "minecraft:repair_cost" => REPAIR_COST,
            "minecraft:tooltip_display" => TOOLTIP_DISPLAY,
            "minecraft:custom_name" => CUSTOM_NAME,
            "minecraft:custom_data" => CUSTOM_DATA,
            "minecraft:custom_model_data" => CUSTOM_MODEL_DATA,
            "minecraft:unbreakable" => UNBREAKABLE,
            "minecraft:profile" => PROFILE,
            "minecraft:rarity" => RARITY,
            "minecraft:lore" => LORE,
            "minecraft:attribute_modifiers" => ATTRIBUTES,
            _ => 0,
        }
    }
}

/// Settings outside the inferred declaration's vocabulary. The item (review17 F5)
/// declaration is `minecraft:brick` plus `max_stack_size`, `rarity`, the crafting remainder, the
/// lore and the jar's own component types; anything else the builder set (a `FOOD`, an
/// `EQUIPPABLE`, a tool's `MAX_DAMAGE`, a description id) is missing from the declared item, so
/// the declaration is counted, as a lore it cannot encode is (`LORE_UNENCODED`), until the
/// loader's vocabulary carries it. One bit per kind, so a count names what was dropped.
pub(crate) mod uncarried {
    pub(crate) const MAX_DAMAGE: u32 = 1 << 0;
    pub(crate) const FOOD: u32 = 1 << 1;
    pub(crate) const EQUIPPABLE: u32 = 1 << 2;
    pub(crate) const TOOL: u32 = 1 << 3;
    pub(crate) const ATTRIBUTES: u32 = 1 << 4;
    pub(crate) const ENCHANT_REPAIR: u32 = 1 << 5;
    pub(crate) const DESCRIPTION: u32 = 1 << 6;
    pub(crate) const FEATURES: u32 = 1 << 7;
    pub(crate) const FIRE_RESISTANT: u32 = 1 << 8;
    pub(crate) const OTHER: u32 = 1 << 9;
    /// The item is a vanilla `Item` subclass (`SpawnEggItem`, `ArrowItem`) whose own methods are
    /// vanilla behaviour the inferred `minecraft:brick` declaration does not carry.
    pub(crate) const VANILLA_CLASS: u32 = 1 << 10;

    // Item and block builders have independent rows. An omission belongs
    // to the constructor snapshot even if a later setter changes its value.
    pub(crate) const OPAQUE_MAP_COLOR: u32 = 1;
    pub(crate) const OPAQUE_SOUND_TYPE: u32 = 1 << 1;
    pub(crate) const OPAQUE_PUSH_REACTION: u32 = 1 << 2;
    pub(crate) const BLOCK_SETTINGS: u32 = (1 << BLOCK_KEYS.len()) - 1;
    pub(crate) const BLOCK_KEYS: &[(&str, &str)] = &[
        (
            "mapColor",
            "net/minecraft/core/Registry#register minecraft:block: the declaration cannot carry the requested map color",
        ),
        (
            "sound",
            "net/minecraft/core/Registry#register minecraft:block: the declaration cannot carry the requested sounds",
        ),
        (
            "pushReaction",
            "net/minecraft/core/Registry#register minecraft:block: the declaration cannot carry the requested push reaction",
        ),
        (
            "lightLevel",
            "net/minecraft/core/Registry#register minecraft:block: the declaration cannot carry the requested lightLevel",
        ),
        (
            "instrument",
            "net/minecraft/core/Registry#register minecraft:block: the declaration cannot carry the requested instrument",
        ),
        (
            "offsetType",
            "net/minecraft/core/Registry#register minecraft:block: the declaration cannot carry the requested offsetType",
        ),
        (
            "bounceRestitution",
            "net/minecraft/core/Registry#register minecraft:block: the declaration cannot carry the requested bounceRestitution",
        ),
        (
            "fallDistanceReduction",
            "net/minecraft/core/Registry#register minecraft:block: the declaration cannot carry the requested fallDistanceReduction",
        ),
        (
            "dynamicShape",
            "net/minecraft/core/Registry#register minecraft:block: the declaration cannot carry the requested dynamicShape",
        ),
        (
            "noLootTable",
            "net/minecraft/core/Registry#register minecraft:block: the declaration cannot carry the requested noLootTable",
        ),
        (
            "ignitedByLava",
            "net/minecraft/core/Registry#register minecraft:block: the declaration cannot carry the requested ignitedByLava",
        ),
        (
            "liquid",
            "net/minecraft/core/Registry#register minecraft:block: the declaration cannot carry the requested liquid",
        ),
        (
            "forceSolidOn",
            "net/minecraft/core/Registry#register minecraft:block: the declaration cannot carry the requested forceSolidOn",
        ),
        (
            "forceSolidOff",
            "net/minecraft/core/Registry#register minecraft:block: the declaration cannot carry the requested forceSolidOff",
        ),
        (
            "air",
            "net/minecraft/core/Registry#register minecraft:block: the declaration cannot carry the requested air",
        ),
        (
            "noTerrainParticles",
            "net/minecraft/core/Registry#register minecraft:block: the declaration cannot carry the requested noTerrainParticles",
        ),
        (
            "replaceable",
            "net/minecraft/core/Registry#register minecraft:block: the declaration cannot carry the requested replaceable",
        ),
        (
            "overrideLootTable",
            "net/minecraft/core/Registry#register minecraft:block: the declaration cannot carry the requested overrideLootTable",
        ),
        (
            "isValidSpawn",
            "net/minecraft/core/Registry#register minecraft:block: the declaration cannot carry the requested isValidSpawn",
        ),
        (
            "isViewBlocking",
            "net/minecraft/core/Registry#register minecraft:block: the declaration cannot carry the requested isViewBlocking",
        ),
        (
            "isRedstoneConductor",
            "net/minecraft/core/Registry#register minecraft:block: the declaration cannot carry the requested isRedstoneConductor",
        ),
        (
            "isSuffocating",
            "net/minecraft/core/Registry#register minecraft:block: the declaration cannot carry the requested isSuffocating",
        ),
        (
            "postProcess",
            "net/minecraft/core/Registry#register minecraft:block: the declaration cannot carry the requested postProcess",
        ),
        (
            "emissiveRendering",
            "net/minecraft/core/Registry#register minecraft:block: the declaration cannot carry the requested emissiveRendering",
        ),
        (
            "requiredFeatures",
            "net/minecraft/core/Registry#register minecraft:block: the declaration cannot carry the requested requiredFeatures",
        ),
        (
            "overrideDescription",
            "net/minecraft/core/Registry#register minecraft:block: the declaration cannot carry the requested overrideDescription",
        ),
    ];

    /// Only called for an audited setter with no SDK writes. Never
    /// classify an unknown overload or a refused operand by name alone.
    pub(crate) fn block_setting(name: &str) -> u32 {
        BLOCK_KEYS
            .iter()
            .position(|(setter, _)| *setter == name)
            .map_or(0, |index| 1 << index)
    }

    /// Every item kind with the unknown-call key its declaration is counted under.
    pub(crate) const KEYS: [(u32, &str); 11] = [
        (
            MAX_DAMAGE,
            "net/minecraft/core/Registry#register minecraft:item: the declaration cannot carry minecraft:max_damage",
        ),
        (
            FOOD,
            "net/minecraft/core/Registry#register minecraft:item: the declaration cannot carry minecraft:food / consumable / use components",
        ),
        (
            EQUIPPABLE,
            "net/minecraft/core/Registry#register minecraft:item: the declaration cannot carry minecraft:equippable",
        ),
        (
            TOOL,
            "net/minecraft/core/Registry#register minecraft:item: the declaration cannot carry minecraft:tool / weapon components",
        ),
        (
            ATTRIBUTES,
            "net/minecraft/core/Registry#register minecraft:item: the declaration cannot carry minecraft:attribute_modifiers",
        ),
        (
            ENCHANT_REPAIR,
            "net/minecraft/core/Registry#register minecraft:item: the declaration cannot carry minecraft:enchantable / repairable",
        ),
        (
            DESCRIPTION,
            "net/minecraft/core/Registry#register minecraft:item: the declaration cannot carry the item's description id",
        ),
        (
            FEATURES,
            "net/minecraft/core/Registry#register minecraft:item: the declaration cannot carry the item's required features",
        ),
        (
            FIRE_RESISTANT,
            "net/minecraft/core/Registry#register minecraft:item: the declaration cannot carry minecraft:damage_resistant",
        ),
        (
            OTHER,
            "net/minecraft/core/Registry#register minecraft:item: the declaration cannot carry a vanilla component the builder set",
        ),
        (
            VANILLA_CLASS,
            "net/minecraft/core/Registry#register minecraft:item: the declaration cannot carry the vanilla item class's behaviour",
        ),
    ];

    /// The kind a vanilla data component id the declaration cannot carry is, `0` for one it
    /// carries (`max_stack_size`, `rarity`, `lore`).
    pub(crate) fn of_component(id: &str) -> u32 {
        match id {
            "minecraft:max_stack_size" | "minecraft:rarity" | "minecraft:lore" => 0,
            "minecraft:max_damage" | "minecraft:damage" | "minecraft:unbreakable" => MAX_DAMAGE,
            "minecraft:food"
            | "minecraft:consumable"
            | "minecraft:use_remainder"
            | "minecraft:use_cooldown"
            | "minecraft:villager_food" => FOOD,
            "minecraft:equippable" => EQUIPPABLE,
            "minecraft:tool" | "minecraft:weapon" | "minecraft:block_transformer" => TOOL,
            "minecraft:attribute_modifiers" => ATTRIBUTES,
            "minecraft:enchantable" | "minecraft:repairable" => ENCHANT_REPAIR,
            "minecraft:damage_resistant" => FIRE_RESISTANT,
            _ => OTHER,
        }
    }
}

/// The block a copy factory read a builder's settings from, when it knew them all.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CopiedFrom {
    /// The vanilla block of this id (`vanilla_copy_sources.rs`).
    Vanilla(&'static str),
    /// A mod's own block, by the origin of its handle (`plain_copies.rs`).
    Jar(u64),
}

/// A builder's recorded settings and id. Compared by content.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct BuilderSettings {
    /// `(setting, recorded text)`, sorted by setting name, at most [`MAX_BUILDER_PROPERTIES`].
    /// A boxed slice is exactly sized; builders set a few settings, so each insert reallocating
    /// costs nothing that matters. Setting names are mostly static (`stacksTo`), so they borrow;
    /// a component setting names its type's marker and owns its text.
    entries: Box<[(Cow<'static, str>, String)]>,
    /// The `ResourceKey` the builder's last non-null `setId` stored (MC 26.3: `putfield id`;
    /// `setId(null)` clears it). On an object's row: the key its constructor read. See
    /// `StdHost::item_property_builders` for what a future model must read here.
    id: Option<Value>,
    /// The [`facet`]s whose value the host does not know.
    unknown: u32,
    /// The [`uncarried`] kinds the builder set: what an inferred declaration would drop.
    uncarried: u32,
    /// The `MapColor` id every state of the block has, when the last `mapColor` proved one.
    map_color: Option<u8>,
    /// The `ContextIntProviders` id the last `cookingFuel` proved (`item_fuel.rs`).
    cooking_fuel: Option<&'static str>,
    /// The JSON of the `ItemAttributeModifiers` the last `attributes` was given, when all of it
    /// is known (`item_attributes.rs`). Not one of `entries`, so a full record keeps it too.
    item_attributes: Option<Box<str>>,
    /// Only on a constructed item's copy of its attribute list. The JVM checked that
    /// this receiver extends neither class whose initializer Core Lib skips.
    pub(crate) attributes_outside_core_lib: bool,
    /// One-based serial of the original block factory builder, preserved by
    /// copy-on-write. `ofLegacyCopy` reads the source block's live properties.
    /// An ordinary registration still sees only the constructor snapshot.
    pub(crate) block_factory: Option<std::num::NonZeroUsize>,
    /// Set once, by the copy factory. A later setter leaves it: it names the block, and does not
    /// say that the settings are still that block's (`hotspot_api/blocks/stairs.rs`).
    pub(crate) copied_from: Option<CopiedFrom>,
    /// `ofFullCopy` made this builder, so its loot function is the source block's.
    pub(crate) drops_copied: bool,
}

impl BuilderSettings {
    /// The recorded text of `setting`.
    pub(crate) fn get(&self, setting: &str) -> Option<&String> {
        self.find(setting).ok().map(|index| &self.entries[index].1)
    }

    pub(crate) fn contains_key(&self, setting: &str) -> bool {
        self.find(setting).is_ok()
    }

    /// Every setting, in name order.
    pub(crate) fn iter(&self) -> impl Iterator<Item = (&str, &String)> {
        self.entries
            .iter()
            .map(|(setting, text)| (setting.as_ref(), text))
    }

    /// Whether any of `facets` is unknown.
    pub(crate) fn unknown(&self, facets: u32) -> bool {
        self.unknown & facets != 0
    }

    /// Mark `facets` unknown: written with values the host does not know.
    pub(crate) fn mark_unknown(&mut self, facets: u32) {
        self.unknown |= facets;
    }

    /// Every [`facet`] whose value the host does not know.
    pub(crate) fn unknown_bits(&self) -> u32 {
        self.unknown
    }

    /// The proven constant map color, unless a later call may have written another.
    pub(crate) fn map_color(&self) -> Option<u8> {
        self.map_color.filter(|_| !self.unknown(facet::MAP_COLOR))
    }

    /// Store what the last `mapColor` proved. A proven color is known again.
    pub(crate) fn set_map_color(&mut self, color: Option<u8>) {
        self.map_color = color;
        if color.is_some() {
            self.unknown &= !facet::MAP_COLOR;
        }
    }

    /// The proven cooking fuel. A record an unmodelled setter left unknown declares nothing, so
    /// no facet guards it.
    pub(crate) fn cooking_fuel(&self) -> Option<&'static str> {
        self.cooking_fuel
    }

    /// Store what the last call that sets a cooking fuel proved.
    pub(crate) fn set_cooking_fuel(&mut self, fuel: Option<&'static str>) {
        self.cooking_fuel = fuel;
    }

    /// The exact attribute modifiers, unless a later call may have written others.
    pub(crate) fn item_attributes(&self) -> Option<&str> {
        self.item_attributes
            .as_deref()
            .filter(|_| !self.unknown(facet::ATTRIBUTES))
    }

    /// Store what the last call that sets the attribute modifiers proved. A proven list is known
    /// again.
    pub(crate) fn set_item_attributes(&mut self, json: Option<Box<str>>) {
        if json.is_some() {
            self.unknown &= !facet::ATTRIBUTES;
        }
        self.attributes_outside_core_lib = false;
        self.item_attributes = json;
    }

    /// Whether the record proves a component a write of the builder's initializer would replace.
    pub(crate) fn proves_component(&self) -> bool {
        self.cooking_fuel.is_some() || self.item_attributes.is_some()
    }

    /// Forget every component [`Self::proves_component`] asks about.
    pub(crate) fn forget_proven_components(&mut self) {
        self.cooking_fuel = None;
        self.set_item_attributes(None);
    }

    /// The [`uncarried`] kinds the builder set.
    pub(crate) fn uncarried(&self) -> u32 {
        self.uncarried
    }

    /// Note that the builder set values of the [`uncarried`] `kinds`.
    pub(crate) fn mark_uncarried(&mut self, kinds: u32) {
        self.uncarried |= kinds;
    }

    /// Note that the builder set the [`uncarried`] `kinds` back to what an inferred declaration
    /// carries (`useItemDescriptionPrefix()` restores the default description id).
    pub(crate) fn clear_uncarried(&mut self, kinds: u32) {
        self.uncarried &= !kinds;
    }

    /// Record `setting` (replacing its earlier text); its [`facet`] is known again. Past [`MAX_BUILDER_PROPERTIES`] distinct
    /// settings a new one is dropped and this answers `false`: the record no longer holds the
    /// builder's whole chain, so the caller counts the call.
    #[must_use]
    pub(crate) fn insert(&mut self, setting: Cow<'static, str>, text: String) -> bool {
        let known = facet::of_setting(&setting);
        match self.find(&setting) {
            Ok(index) => self.entries[index].1 = text,
            Err(index) if self.entries.len() < MAX_BUILDER_PROPERTIES => {
                let mut entries = std::mem::take(&mut self.entries).into_vec();
                entries.insert(index, (setting, text));
                self.entries = entries.into_boxed_slice();
            }
            Err(_) => return false,
        }
        self.unknown &= !known;
        true
    }

    /// Take the settings of the facets `copied` from `source`, as `ofFullCopy` / `ofLegacyCopy`
    /// put them on this new builder. Only for a `source` that knows every one of them
    /// (`StdHost::plain_copy_source`). A setting this record has no room for leaves them unknown.
    pub(crate) fn copy_known(&mut self, source: &Self, copied: u32) {
        let mut whole = true;
        for (setting, text) in &source.entries {
            if facet::of_setting(setting) & copied != 0 {
                whole &= self.insert(setting.clone(), text.clone());
            }
        }
        if !whole {
            self.mark_unknown(copied);
        }
    }

    /// Forget `setting`, as if no call had written it. Its [`facet`] is left as it is.
    pub(crate) fn remove(&mut self, setting: &str) {
        if let Ok(index) = self.find(setting) {
            let mut entries = std::mem::take(&mut self.entries).into_vec();
            entries.remove(index);
            self.entries = entries.into_boxed_slice();
        }
    }

    /// The key the last non-null `setId` stored.
    pub(crate) fn id(&self) -> Option<&Value> {
        self.id.as_ref()
    }

    pub(crate) fn set_id(&mut self, id: Option<Value>) {
        self.id = id;
    }

    /// The settings as a map, for the public record readers.
    pub(crate) fn to_map(&self) -> BTreeMap<String, String> {
        self.iter()
            .map(|(setting, text)| (setting.to_owned(), text.clone()))
            .collect()
    }

    /// What this record takes on the heap with its `Arc` (header, the struct, the slice and
    /// every owned text), for the resident bound (`heap.rs` `heap_bytes`). The id's own bytes
    /// are the caller's to add (`value_bytes`).
    pub(crate) fn heap_bytes(&self) -> usize {
        // `Arc`'s strong and weak counts precede the value.
        2 * std::mem::size_of::<usize>()
            + std::mem::size_of::<Self>()
            + std::mem::size_of_val(&*self.entries)
            + self.item_attributes.as_ref().map_or(0, |json| json.len())
            + self
                .entries
                .iter()
                .map(|(setting, text)| {
                    let owned = match setting {
                        Cow::Borrowed(_) => 0,
                        Cow::Owned(text) => text.capacity(),
                    };
                    owned + text.capacity()
                })
                .sum::<usize>()
    }

    fn find(&self, setting: &str) -> Result<usize, usize> {
        self.entries
            .binary_search_by(|(name, _)| name.as_ref().cmp(setting))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_stay_sorted_bounded_and_shared_until_written() {
        let mut settings = BuilderSettings::default();
        assert!(settings.insert("stacksTo".into(), "16".into()));
        assert!(settings.insert("durability".into(), "32".into()));
        assert!(settings.insert("stacksTo".into(), "1".into()));
        assert_eq!(
            settings.iter().collect::<Vec<_>>(),
            [
                ("durability", &"32".to_owned()),
                ("stacksTo", &"1".to_owned())
            ]
        );
        let kept = (0..MAX_BUILDER_PROPERTIES)
            .map(|index| settings.insert(Cow::Owned(format!("extra{index:02}")), String::new()))
            .filter(|kept| *kept)
            .count();
        assert_eq!(
            kept,
            MAX_BUILDER_PROPERTIES - 2,
            "past the bound a new setting is refused"
        );
        assert_eq!(settings.iter().count(), MAX_BUILDER_PROPERTIES);
        assert!(settings.contains_key("stacksTo"));
        // A setting it already holds is still updated at the bound.
        assert!(settings.insert("stacksTo".into(), "2".into()));

        // Copy-on-write: the object keeps what its builder held when it was built.
        let mut builder: BuilderRow = Arc::new(settings);
        let object = Arc::clone(&builder);
        assert!(Arc::make_mut(&mut builder).insert("stacksTo".into(), "64".into()));
        assert_eq!(object.get("stacksTo").map(String::as_str), Some("2"));
        assert_eq!(builder.get("stacksTo").map(String::as_str), Some("64"));
    }

    /// The attribute modifiers take no setting's room, are charged to the heap, and stay with an
    /// object when its builder changes. A write that may replace them hides them until the next
    /// proven list.
    #[test]
    fn attribute_modifiers_are_kept_beside_a_full_record() {
        let mut settings = BuilderSettings::default();
        for index in 0..MAX_BUILDER_PROPERTIES {
            assert!(settings.insert(Cow::Owned(format!("extra{index:02}")), String::new()));
        }
        let empty = settings.heap_bytes();
        settings.set_item_attributes(Some("[1]".into()));
        assert_eq!(settings.item_attributes(), Some("[1]"));
        assert_eq!(settings.heap_bytes(), empty + 3);
        assert_eq!(settings.iter().count(), MAX_BUILDER_PROPERTIES);

        let mut builder: BuilderRow = Arc::new(settings);
        let object = Arc::clone(&builder);
        let row = Arc::make_mut(&mut builder);
        // Cloning a key can shrink its spare capacity. Compare the same row
        // before and after dropping the three bytes of component text.
        let cloned = row.heap_bytes();
        row.mark_unknown(facet::of_component("minecraft:attribute_modifiers"));
        assert_eq!(row.item_attributes(), None);
        row.set_item_attributes(None);
        assert_eq!(row.heap_bytes() + 3, cloned);
        row.set_item_attributes(Some("[]".into()));
        assert_eq!(row.item_attributes(), Some("[]"));
        row.mark_unknown(facet::ALL);
        assert_eq!(row.item_attributes(), None);
        assert_eq!(object.item_attributes(), Some("[1]"));
    }
}

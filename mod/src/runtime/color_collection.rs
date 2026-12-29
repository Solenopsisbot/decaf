//! Vanilla 26.3's `net.minecraft.world.level.block.ColorCollection`.
//!
//! The record holds one value per dye colour, in `DyeColor` order, and mods
//! derive their sixteen coloured block ids from it
//! (`ColorCollection.prefixWithColor(ColorCollection.create("canvas_sign"))
//! .map(...)`, then `white()`... in Farmer's Delight). `map` runs a jar
//! function per colour, so the collection lives in the interpreter: its values
//! are kept like an array's (the runtime's `arrays` table), and every member
//! answers from them exactly as the record's own code would. The collection
//! is a [`HostKind::ColorCollection`] handle (#156 P11), not text: it used to
//! be an `array/color-collection/<n>` marker, which a jar string could spell
//! and which read as an array.

use super::*;
use crate::runtime::host_ref::{HostKind, HostRef, Methods};

pub(crate) const OWNER: &str = "net/minecraft/world/level/block/ColorCollection";
const DESCRIPTOR: &str = "Lnet/minecraft/world/level/block/ColorCollection;";

/// `DyeColor` order: the record's components, `getName()` of each constant
/// and the accessor names.
const COLORS: [(&str, &str, &str); 16] = [
    ("WHITE", "white", "white"),
    ("ORANGE", "orange", "orange"),
    ("MAGENTA", "magenta", "magenta"),
    ("LIGHT_BLUE", "light_blue", "lightBlue"),
    ("YELLOW", "yellow", "yellow"),
    ("LIME", "lime", "lime"),
    ("PINK", "pink", "pink"),
    ("GRAY", "gray", "gray"),
    ("LIGHT_GRAY", "light_gray", "lightGray"),
    ("CYAN", "cyan", "cyan"),
    ("PURPLE", "purple", "purple"),
    ("BLUE", "blue", "blue"),
    ("BROWN", "brown", "brown"),
    ("GREEN", "green", "green"),
    ("RED", "red", "red"),
    ("BLACK", "black", "black"),
];

/// Whether `name` is the serialized name of a vanilla `DyeColor`.
pub(crate) fn is_dye_name(name: &str) -> bool {
    COLORS.iter().any(|&(_, serialized, _)| serialized == name)
}

impl<H: Host> Runtime<'_, H> {
    fn color_collection(&mut self, values: Vec<Value>) -> Value {
        // Realpack-r14: numbered from the host session's floor like every other array.
        self.sync_allocation_floor();
        let key = format!("color-collection#{}", self.next_array);
        self.next_array += 1;
        self.publish_allocation_floor();
        self.arrays.insert(key.clone(), values.into());
        Value::Host(HostRef::new(HostKind::ColorCollection, key))
    }

    /// The sixteen values of a collection this runtime built.
    fn color_values(&self, value: &Value) -> Option<Vec<Value>> {
        match value {
            Value::Host(handle) if handle.kind() == HostKind::ColorCollection => self
                .arrays
                .get(handle.key())
                .map(|array| array.values().into_owned()),
            _ => None,
        }
    }

    pub(super) fn invoke_color_collection(
        &mut self,
        r: &MethodRef,
        receiver: Option<&Value>,
        args: &[Value],
    ) -> Result<Option<Value>, NativeError> {
        if r.owner != OWNER {
            return Ok(None);
        }
        let result = |value: Value| Ok(Some(value));
        match (r.name.as_str(), receiver) {
            ("create", None) if r.descriptor == format!("(Ljava/lang/Object;){DESCRIPTOR}") => {
                let value = args.first().cloned().unwrap_or(Value::Ref(None));
                let collection = self.color_collection(vec![value; 16]);
                result(collection)
            }
            ("prefixWithColor", None) => {
                let Some(values) = args.first().and_then(|value| self.color_values(value)) else {
                    return Ok(None);
                };
                let prefixed = COLORS
                    .iter()
                    .zip(values)
                    .map(|((_, name, _), value)| {
                        Value::Ref(Some(format!("{name}_{}", expect_string(&value))))
                    })
                    .collect();
                let collection = self.color_collection(prefixed);
                result(collection)
            }
            ("zipMap" | "zipApply", None) => {
                let (Some(left), Some(right), Some(function)) = (
                    args.first().and_then(|value| self.color_values(value)),
                    args.get(1).and_then(|value| self.color_values(value)),
                    args.get(2).cloned(),
                ) else {
                    return Ok(None);
                };
                let mut mapped = Vec::with_capacity(16);
                for (left, right) in left.into_iter().zip(right) {
                    let Some(value) = self.invoke_callback(&function, &[left, right])? else {
                        return Ok(None);
                    };
                    mapped.push(value);
                }
                if r.name == "zipApply" {
                    return result(Value::Void);
                }
                let collection = self.color_collection(mapped);
                result(collection)
            }
            (name, Some(receiver)) => {
                let Some(values) = self.color_values(receiver) else {
                    return Ok(None);
                };
                if let Some(index) = COLORS.iter().position(|(_, _, accessor)| *accessor == name)
                    && r.descriptor == "()Ljava/lang/Object;"
                {
                    return result(values[index].clone());
                }
                match name {
                    "pick" => {
                        let color = args
                            .first()
                            .and_then(expect_ref)
                            .cloned()
                            .unwrap_or_default();
                        let constant = color.rsplit('/').next().unwrap_or_default();
                        match COLORS.iter().position(|(name, _, _)| *name == constant) {
                            Some(index) => result(values[index].clone()),
                            None => Ok(None),
                        }
                    }
                    "map" | "forEach" => {
                        let Some(function) = args.first().cloned() else {
                            return Ok(None);
                        };
                        let mut mapped = Vec::with_capacity(16);
                        for value in values {
                            let Some(value) = self.invoke_callback(&function, &[value])? else {
                                return Ok(None);
                            };
                            mapped.push(value);
                        }
                        if name == "forEach" {
                            return result(Value::Void);
                        }
                        let collection = self.color_collection(mapped);
                        result(collection)
                    }
                    "asList" => {
                        let list = self.host.invoke(
                            &MethodRef {
                                owner: "java/util/List".into(),
                                name: "of".into(),
                                descriptor: "([Ljava/lang/Object;)Ljava/util/List;".into(),
                            },
                            &values,
                        )?;
                        result(list)
                    }
                    _ => Ok(None),
                }
            }
            _ => Ok(None),
        }
    }
}

/// The record's `Object` methods. Its `toString`/`hashCode` and its `equals`
/// against another collection read the sixteen values, which live in the
/// runtime, not the handle: unknown here, so the caller counts them. Only
/// what the handle alone settles is answered: the same collection, and any
/// object that is no `ColorCollection`.
pub(crate) const COLOR_COLLECTION: Methods = Methods {
    to_string: |_, _| Ok(None),
    hash_code: |_, _| Ok(None),
    equals: |handle, other, _| {
        Ok(match other {
            Value::Host(other) if other.kind() == HostKind::ColorCollection => {
                handle.same_object(other).filter(|same| *same)
            }
            _ => Some(false),
        })
    },
    // A record: `ColorCollection`, `Record`, `Object`; the game class is
    // final and implements nothing.
    instance_of: |_, wanted, _| {
        Some(matches!(
            wanted,
            OWNER | "java/lang/Record" | "java/lang/Object"
        ))
    },
    crosses_jars: |_, _| false,
    // Not `Comparable`.
    compare_to: None,
};

// The two Items statics used by Fabric transfer. The captured item tags
// contain the undyed item, then the 16 record components in DyeColor order.
// Require every id and position, not just the shape of the field name.
pub(super) const CAULDRON_LEVEL: &str = "LayeredCauldronBlock.LEVEL";
/// Every ColorCollection static of 26.3's `Blocks` with its 16 component block ids in record
/// order (w1220-p1 offline capture; names and ids only).
const BLOCK_COLOR_COLLECTIONS: &str = crate::runtime::vendored_block_color_collections_26_3_tsv::VENDORED_DATA;
/// Every ColorCollection static of 26.3's `Items`, in the same form: its 16 component item ids.
/// Captured after bootstrap, offline (`unshare -rn`, Temurin 25.0.4.1+1), with the same checks as
/// the blocks: each component is the registry's object at that id, and `asList()` and
/// `pick(DyeColor.values()[i])` give component i.
const ITEM_COLOR_COLLECTIONS: &str = crate::runtime::vendored_item_color_collections_26_3_tsv::VENDORED_DATA;
const INTEGER_PROPERTY: &str = "net/minecraft/world/level/block/state/properties/IntegerProperty";

impl StdHost {
    /// (DyeColor constant, serialized name, record component) in declaration order.
    pub const DYE_COMPONENTS: [(&'static str, &'static str, &'static str); 16] = COLORS;

    /// Only these public static final fields are supported. Called from the
    /// pinned Fabric bridge, never as a fallback for other shim surfaces.
    pub fn transfer_static_field(r: &MethodRef) -> Option<Value> {
        match (r.owner.as_str(), r.name.as_str(), r.descriptor.as_str()) {
            (
                "net/minecraft/world/item/Items",
                field @ ("DYED_BUNDLE" | "DYED_SHULKER_BOX"),
                DESCRIPTOR,
            ) => {
                let value = Value::Host(HostRef::new(
                    HostKind::ColorCollection,
                    format!("Items.{field}"),
                ));
                Self::dyed_items(&value)?;
                Some(value)
            }
            (
                "net/minecraft/world/level/block/LayeredCauldronBlock",
                "LEVEL",
                "Lnet/minecraft/world/level/block/state/properties/IntegerProperty;",
            ) if Self::typed_property_class(CAULDRON_LEVEL) == Some(INTEGER_PROPERTY)
                && Self::cauldron_levels().is_some() =>
            {
                Some(Value::Host(HostRef::new(
                    HostKind::BlockStateProperty,
                    CAULDRON_LEVEL,
                )))
            }
            (
                "net/minecraft/world/level/material/Fluids",
                "EMPTY",
                "Lnet/minecraft/world/level/material/Fluid;",
            )
            | (
                "net/minecraft/world/level/material/Fluids",
                "WATER" | "LAVA",
                "Lnet/minecraft/world/level/material/FlowingFluid;",
            ) => Some(crate::runtime::game_object::server_value(format!(
                "game/fluid/minecraft:{}",
                r.name.to_ascii_lowercase()
            ))),
            _ => None,
        }
    }

    /// The 16 blocks of the `Blocks.<name>` ColorCollection static (`Blocks.WOOL`, `BED`,
    /// `STAINED_GLASS`, ...), in record order, as the registry's own block identities.
    ///
    /// From the w1220-p1 offline capture of the 26.3 server (`block_color_collections_26_3.tsv`):
    /// each row is the field name, then the registry id of each component in record order
    /// (white, orange, ..., black). The capture checked, after bootstrap, that every component
    /// is the registry's object at that id (`BLOCK.getValue(getKey(b)) == b`), that
    /// `pick(DyeColor.values()[i])` is component i and that `asList()` lists them in this order.
    /// Like `Blocks.COPPER_CHEST`, a NeoForge surface or an observed registration at any of these
    /// ids leaves the field unanswered (counted).
    pub fn block_colors(&self, value: &Value) -> Option<Vec<Value>> {
        let ids = self.static_colors(value, "Blocks.", Self::block_color_ids)?;
        self.color_components("minecraft:block", "game/block/", ids)
    }

    /// The 16 items of the `Items.<name>` ColorCollection static (`Items.DYE`, `WOOL`, ...), in
    /// record order, under the rules of [`Self::block_colors`].
    pub fn item_colors(&self, value: &Value) -> Option<Vec<Value>> {
        let ids = self.static_colors(value, "Items.", Self::item_color_ids)?;
        self.color_components("minecraft:item", "game/item/", ids)
    }

    fn static_colors(
        &self,
        value: &Value,
        owner: &str,
        ids: fn(&str) -> Option<Vec<&'static str>>,
    ) -> Option<Vec<&'static str>> {
        let Value::Host(h) = value else {
            return None;
        };
        if h.kind() != HostKind::ColorCollection || self.is_neoforge_game_classes() {
            return None;
        }
        ids(h.key().strip_prefix(owner)?)
    }

    fn color_components(
        &self,
        registry: &str,
        prefix: &str,
        ids: Vec<&'static str>,
    ) -> Option<Vec<Value>> {
        ids.into_iter()
            .map(|id| {
                self.observed_registry_entry(registry, id)
                    .is_none()
                    .then(|| crate::runtime::game_object::server_value(format!("{prefix}{id}")))
            })
            .collect()
    }

    /// The captured component ids of `Blocks.<name>`, or `None` if 26.3's `Blocks` has no
    /// such ColorCollection field.
    pub fn block_color_ids(name: &str) -> Option<Vec<&'static str>> {
        Self::color_ids(BLOCK_COLOR_COLLECTIONS, name)
    }

    /// The captured component ids of `Items.<name>`, or `None` if 26.3's `Items` has no such
    /// ColorCollection field.
    pub fn item_color_ids(name: &str) -> Option<Vec<&'static str>> {
        Self::color_ids(ITEM_COLOR_COLLECTIONS, name)
    }

    fn color_ids(table: &'static str, name: &str) -> Option<Vec<&'static str>> {
        table.lines().find_map(|line| {
            let mut row = line.split('\t');
            (row.next()? == name).then_some(())?;
            let ids: Vec<_> = row.collect();
            (ids.len() == COLORS.len()).then_some(ids)
        })
    }

    pub fn dyed_items(value: &Value) -> Option<Vec<Value>> {
        let Value::Host(h) = value else {
            return None;
        };
        if h.kind() != HostKind::ColorCollection {
            return None;
        }
        let (tag, suffix) = match h.key() {
            "Items.DYED_SHULKER_BOX" => ("minecraft:shulker_boxes", "shulker_box"),
            "Items.DYED_BUNDLE" => ("minecraft:bundles", "bundle"),
            _ => return None,
        };
        let (plain, ids) = crate::runtime::vanilla_item_data::vanilla_item_tag(tag)?.split_first()?;
        if *plain != format!("minecraft:{suffix}") || ids.len() != COLORS.len() {
            return None;
        }
        COLORS
            .iter()
            .zip(ids)
            .map(|((_, name, _), &id)| {
                (id == format!("minecraft:{name}_{suffix}")
                    && crate::runtime::vanilla_items::is_vanilla_item_id(id))
                .then(|| crate::runtime::game_object::server_value(format!("game/item/{id}")))
            })
            .collect()
    }

    /// Reduces only a record component call or this property's list accessor.
    /// No alias with an independently read BlockStateProperties field is needed.
    pub fn transfer_accessor(value: &Value, r: &MethodRef) -> Option<Value> {
        if r.owner == OWNER && r.descriptor == "()Ljava/lang/Object;" {
            let i = COLORS
                .iter()
                .position(|(_, _, accessor)| *accessor == r.name)?;
            return Self::dyed_items(value)?.get(i).cloned();
        }
        if matches!(value, Value::Host(h) if h.kind() == HostKind::BlockStateProperty && h.key() == CAULDRON_LEVEL && h.canonical())
            && matches!(
                r.owner.as_str(),
                INTEGER_PROPERTY | "net/minecraft/world/level/block/state/properties/Property"
            )
            && r.name == "getPossibleValues"
            && r.descriptor == "()Ljava/util/List;"
            && Self::cauldron_levels().is_some()
        {
            return Some(Value::Host(HostRef::new(HostKind::CauldronLevels, "")));
        }
        None
    }

    // The 26.3 capture gives the ordered domain, including its lower bound.
    fn cauldron_levels() -> Option<Vec<Value>> {
        crate::runtime::vanilla_block_state_properties::TABLE.lines()
            .any(|line| line == "LEVEL_CAULDRON|level|integer|[1, 2, 3]|net/minecraft/world/level/block/state/properties/IntegerProperty")
            .then(|| (1..=3).map(|i| Value::Boxed(Boxed::Integer(i))).collect())
    }

    pub(super) fn cauldron_levels_call(&mut self, r: &MethodRef) -> Option<Value> {
        match (r.owner.as_str(), r.name.as_str(), r.descriptor.as_str()) {
            ("java/util/List" | "java/util/Collection", "size", "()I") => Some(Value::Int(
                i32::try_from(Self::cauldron_levels()?.len()).ok()?,
            )),
            (
                "java/util/List" | "java/util/Collection" | "java/lang/Iterable",
                "iterator",
                "()Ljava/util/Iterator;",
            ) => self.new_host_iterator(Self::cauldron_levels()?, None),
            _ => None,
        }
    }
}

#[cfg(test)]
mod transfer_tests {
    use super::*;

    fn member(owner: &str, name: &str, desc: &str) -> MethodRef {
        MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: desc.into(),
        }
    }

    #[test]
    fn dyed_items_are_ordered_existing_items_only() {
        for (field, suffix) in [
            ("DYED_BUNDLE", "bundle"),
            ("DYED_SHULKER_BOX", "shulker_box"),
        ] {
            let mut r = member("net/minecraft/world/item/Items", field, DESCRIPTOR);
            let collection = StdHost::transfer_static_field(&r).unwrap();
            let items = StdHost::dyed_items(&collection).unwrap();
            assert_eq!(items.len(), 16);
            for ((_, name, accessor), value) in COLORS.iter().zip(items) {
                let component = member(OWNER, accessor, "()Ljava/lang/Object;");
                assert_eq!(
                    StdHost::transfer_accessor(&collection, &component),
                    Some(value.clone())
                );
                assert_eq!(
                    value,
                    crate::runtime::game_object::server_value(format!(
                        "game/item/minecraft:{name}_{suffix}"
                    ))
                );
            }
            r.descriptor = "Ljava/lang/Object;".into();
            assert_eq!(StdHost::transfer_static_field(&r), None);
        }
        assert!(StdHost::dyed_items(&Value::Ref(Some("Items.DYED_BUNDLE".into()))).is_none());
        assert!(
            StdHost::dyed_items(&Value::Host(HostRef::new(
                HostKind::ColorCollection,
                "color-collection#1"
            )))
            .is_none()
        );
        assert!(
            StdHost::transfer_static_field(&member(
                "net/minecraft/world/item/Items",
                "WOOL",
                DESCRIPTOR
            ))
            .is_none()
        );
    }

    #[test]
    fn level_domain_and_fluids_do_not_admit_other_properties_or_flowing_variants() {
        let r = member(
            "net/minecraft/world/level/block/LayeredCauldronBlock",
            "LEVEL",
            &format!("L{INTEGER_PROPERTY};"),
        );
        let level = StdHost::transfer_static_field(&r).unwrap();
        let read = member(INTEGER_PROPERTY, "getPossibleValues", "()Ljava/util/List;");
        let levels = StdHost::transfer_accessor(&level, &read).unwrap();
        let mut host = StdHost::new();
        assert_eq!(
            host.invoke_instance(&member("java/util/List", "size", "()I"), &levels, &[])
                .unwrap(),
            Value::Int(3)
        );
        let iterator = host
            .invoke_instance(
                &member("java/util/Collection", "iterator", "()Ljava/util/Iterator;"),
                &levels,
                &[],
            )
            .unwrap();
        let Value::Host(it) = iterator else {
            panic!("expected iterator");
        };
        assert_eq!(
            host.host_iterator_values(it.key()),
            Some(vec![
                Value::Boxed(Boxed::Integer(1)),
                Value::Boxed(Boxed::Integer(2)),
                Value::Boxed(Boxed::Integer(3))
            ])
        );
        assert_eq!(
            StdHost::transfer_accessor(
                &Value::Host(HostRef::new(HostKind::BlockStateProperty, "AGE_7")),
                &read
            ),
            None
        );
        assert_eq!(
            StdHost::transfer_static_field(&member(
                "net/minecraft/world/level/block/state/properties/BlockStateProperties",
                "LEVEL_CAULDRON",
                &r.descriptor
            )),
            None
        );
        for field in ["WATER", "LAVA", "EMPTY", "FLOWING_WATER", "FLOWING_LAVA"] {
            let mut r = member(
                "net/minecraft/world/level/material/Fluids",
                field,
                "Lnet/minecraft/world/level/material/FlowingFluid;",
            );
            assert_eq!(
                StdHost::transfer_static_field(&r).is_some(),
                matches!(field, "WATER" | "LAVA")
            );
            r.descriptor = "Lnet/minecraft/world/level/material/Fluid;".into();
            assert_eq!(
                StdHost::transfer_static_field(&r).is_some(),
                field == "EMPTY"
            );
        }
    }

    /// The 20 captured `Items` ColorCollection statics name vanilla items in record order, a
    /// registration seen at one of the ids or NeoForge leaves the field unanswered, and a field
    /// `Items` does not have is none.
    #[test]
    fn item_colors_are_the_captured_registry_items() {
        let host = StdHost::new();
        assert_eq!(ITEM_COLOR_COLLECTIONS.lines().count(), 20);
        let root = |name: &str| {
            Value::Host(HostRef::new(
                HostKind::ColorCollection,
                format!("Items.{name}"),
            ))
        };
        for line in ITEM_COLOR_COLLECTIONS.lines() {
            let name = line.split('\t').next().unwrap();
            let ids = StdHost::item_color_ids(name).unwrap();
            for ((_, color, _), id) in COLORS.iter().zip(&ids) {
                assert!(id.starts_with(&format!("minecraft:{color}_")), "{id}");
                assert!(crate::runtime::vanilla_items::is_vanilla_item_id(id), "{id}");
            }
            assert_eq!(host.item_colors(&root(name)).unwrap().len(), 16);
            if let Some(items) = StdHost::dyed_items(&root(name)) {
                assert_eq!(host.item_colors(&root(name)), Some(items), "{name}");
            }
        }
        assert_eq!(host.item_colors(&root("WALL_BANNER")), None);
        assert_eq!(host.block_colors(&root("WOOL")), None);
        let neoforge = StdHost::new().with_neoforge_game_classes(true);
        assert_eq!(neoforge.item_colors(&root("DYE")), None);
    }

    /// w1220-p1: the 18 captured `Blocks` ColorCollection statics, in record order, as the
    /// registry's canonical block handles; nothing else, and nothing on NeoForge.
    #[test]
    fn block_colors_are_the_captured_registry_blocks() {
        let host = StdHost::new();
        let names: Vec<_> = BLOCK_COLOR_COLLECTIONS
            .lines()
            .map(|line| line.split('\t').next().unwrap())
            .collect();
        assert_eq!(names.len(), 18);
        for name in [
            "BED",
            "WOOL",
            "STAINED_GLASS",
            "CONCRETE_STAIRS",
            "DYED_CANDLE_CAKE",
        ] {
            assert!(names.contains(&name), "{name}");
        }
        let wool = Value::Host(HostRef::new(HostKind::ColorCollection, "Blocks.WOOL"));
        let blocks = host.block_colors(&wool).unwrap();
        for ((_, color, _), block) in COLORS.iter().zip(&blocks) {
            assert_eq!(
                block,
                &crate::runtime::game_object::server_value(format!("game/block/minecraft:{color}_wool"))
            );
            assert!(matches!(block, Value::Host(h) if h.canonical()));
        }
        let glass = Value::Host(HostRef::new(
            HostKind::ColorCollection,
            "Blocks.STAINED_GLASS",
        ));
        assert_eq!(
            host.block_colors(&glass).unwrap()[15],
            crate::runtime::game_object::server_value("game/block/minecraft:black_stained_glass".into())
        );
        for key in ["Blocks.NOT_A_FIELD", "Items.DYED_BUNDLE", "WOOL", "Blocks."] {
            let other = Value::Host(HostRef::new(HostKind::ColorCollection, key));
            assert!(host.block_colors(&other).is_none(), "{key}");
        }
        let neoforge = StdHost::new().with_neoforge_game_classes(true);
        assert!(neoforge.block_colors(&wool).is_none());
    }
}

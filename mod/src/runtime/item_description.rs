//! The description id of an item, as the `minecraft:item_name` component its declaration takes.
//!
//! MC 26.3 (javap): `Item$Properties` holds a `descriptionId` function of the item's key. Its
//! constructor and `useItemDescriptionPrefix()` store the one that gives `item.<namespace>.<path>`,
//! `useBlockDescriptionPrefix()` the one that gives `block.<namespace>.<path>`, both by
//! `Util.makeDescriptionId`, and `overrideDescription(String)` one that gives its argument.
//! `Item.<init>` asks it (`effectiveDescriptionId`) and hands `Component.translatable(id)` to
//! `finalizeInitializer`, which sets `ITEM_NAME` after every component the builder set. So the
//! description id decides the component whatever `component(ITEM_NAME, ..)` was given, and the
//! component is all of the description id: `Item.getName(ItemStack)` reads it from the stack, and
//! of vanilla's only the classes of [`READS_ITS_ID`] do otherwise. A mod's class may declare its
//! own `getName`: such an item's name is not known.
//!
//! A new item's own `item.<namespace>.<path>` is the declaration's default and is not stated.
//!
//! Counted as before: a text the host does not hold as a string (or `null`), an item whose key is
//! not known, an item of one of those classes, one whose own classes declare `getName` or have a
//! Mixin, a NeoForge surface, and an item whose name the launch's Mixins may change on its way
//! ([`StdHost::item_component_kept`]) or where a stack is asked for it.
use std::collections::{BTreeMap, BTreeSet};

use crate::runtime::builder_settings::uncarried;
use crate::runtime::value_class::{Shape, string_shape};
use crate::runtime::{
    ITEM_CLASS, ITEM_PROPERTIES_CLASS, MethodRef, RegistryDeclaration, StdHost, Value,
    builder_row_mut, description_id, entity_builder, expect_ref, host_ids, jar_object,
};

/// The component's id.
pub const COMPONENT: &str = "minecraft:item_name";

/// The [`RegistryDeclaration::Item`] property holding the component's JSON.
pub(crate) const PROPERTY: &str = "component:minecraft:item_name";

const ITEM_STACK: &str = "net/minecraft/world/item/ItemStack";
const DEPENDANT: &str = "net/minecraft/resources/DependantName";
const DEPENDANT_DESC: &str = "Lnet/minecraft/resources/DependantName;";
const TEXT: &str = "net/minecraft/network/chat/Component";
const RESOURCE_KEY: &str = "net/minecraft/resources/ResourceKey";
const RETURNS_SELF: &str = "()Lnet/minecraft/world/item/Item$Properties;";
const OVERRIDE: &str = "(Ljava/lang/String;)Lnet/minecraft/world/item/Item$Properties;";

/// The vanilla items whose name is not, or not only, the component: each class of 26.3 that
/// declares `getName(ItemStack)` or reads `Item.descriptionId` after the constructor, and the
/// vanilla classes that extend one (every item class of the game jar was read for both).
/// `Item.getDescriptionId` is final.
const READS_ITS_ID: [&str; 11] = [
    "net/minecraft/world/item/AirItem",
    "net/minecraft/world/item/CompassItem",
    "net/minecraft/world/item/DebugStickItem",
    "net/minecraft/world/item/DiscFragmentItem",
    "net/minecraft/world/item/LingeringPotionItem",
    "net/minecraft/world/item/PlayerHeadItem",
    "net/minecraft/world/item/PotionItem",
    "net/minecraft/world/item/ShieldItem",
    "net/minecraft/world/item/SplashPotionItem",
    "net/minecraft/world/item/ThrowablePotionItem",
    "net/minecraft/world/item/TippedArrowItem",
];

/// What a builder's `descriptionId` gives.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum Description {
    /// `item.<namespace>.<path>`, or one that is not known: the row's
    /// [`uncarried::DESCRIPTION`] says which.
    #[default]
    Unstated,
    /// `block.<namespace>.<path>`.
    Block,
    /// The same text for every key.
    Fixed(Box<str>),
}

/// The method of `Item` a stack's name comes from.
const GET_NAME: (&str, &str) = (
    "getName",
    "(Lnet/minecraft/world/item/ItemStack;)Lnet/minecraft/network/chat/Component;",
);

/// Every method between the setter and the name a stack shows, beside those that take the
/// components on.
const METHODS: &[(&str, &str, &str)] = &[
    (ITEM_CLASS, GET_NAME.0, GET_NAME.1),
    (
        ITEM_STACK,
        "getItemName",
        "()Lnet/minecraft/network/chat/Component;",
    ),
    (
        ITEM_STACK,
        "getHoverName",
        "()Lnet/minecraft/network/chat/Component;",
    ),
    (
        ITEM_PROPERTIES_CLASS,
        "useBlockDescriptionPrefix",
        RETURNS_SELF,
    ),
    (ITEM_PROPERTIES_CLASS, "overrideDescription", OVERRIDE),
    (
        ITEM_PROPERTIES_CLASS,
        "effectiveDescriptionId",
        "()Ljava/lang/String;",
    ),
    (
        ITEM_PROPERTIES_CLASS,
        "itemIdOrThrow",
        "()Lnet/minecraft/resources/ResourceKey;",
    ),
    (
        DEPENDANT,
        "fixed",
        "(Ljava/lang/Object;)Lnet/minecraft/resources/DependantName;",
    ),
    (
        TEXT,
        "translatable",
        "(Ljava/lang/String;)Lnet/minecraft/network/chat/MutableComponent;",
    ),
    (
        RESOURCE_KEY,
        "identifier",
        "()Lnet/minecraft/resources/Identifier;",
    ),
];

/// The fields that hold the value on the way.
const FIELDS: &[(&str, &str, &str)] = &[
    (ITEM_PROPERTIES_CLASS, "descriptionId", DEPENDANT_DESC),
    (
        ITEM_PROPERTIES_CLASS,
        "BLOCK_DESCRIPTION_ID",
        DEPENDANT_DESC,
    ),
    (
        ITEM_PROPERTIES_CLASS,
        "id",
        "Lnet/minecraft/resources/ResourceKey;",
    ),
    (ITEM_CLASS, "descriptionId", "Ljava/lang/String;"),
    (
        "net/minecraft/core/component/DataComponents",
        "ITEM_NAME",
        "Lnet/minecraft/core/component/DataComponentType;",
    ),
];

/// The component as `ComponentSerialization.CODEC` writes `Component.translatable(key)`.
fn component_json(key: &str) -> serde_json::Value {
    serde_json::json!({ "translate": key })
}

/// The key in a component this module wrote, `None` for any other text.
fn translation_key(text: &str) -> Option<String> {
    let component: serde_json::Value = serde_json::from_str(text).ok()?;
    let key = component["translate"].as_str()?;
    (component == component_json(key)).then(|| key.to_owned())
}

impl StdHost {
    /// Note what the builder method `setter` left as the description id of the tracked item
    /// builder `marker`. The caller keeps [`uncarried::DESCRIPTION`] for each of these setters
    /// and takes it back for `useItemDescriptionPrefix()`.
    pub(crate) fn note_item_description(
        &mut self,
        marker: &str,
        setter: &MethodRef,
        args: &[Value],
    ) {
        if setter.owner != ITEM_PROPERTIES_CLASS {
            return;
        }
        let description = match (setter.name.as_str(), setter.descriptor.as_str(), args) {
            ("useBlockDescriptionPrefix", RETURNS_SELF, []) => Description::Block,
            ("overrideDescription", OVERRIDE, [Value::Ref(Some(text))])
                if string_shape(text) == Shape::String =>
            {
                Description::Fixed(text.as_str().into())
            }
            (
                "useBlockDescriptionPrefix" | "overrideDescription" | "useItemDescriptionPrefix",
                ..,
            ) => Description::Unstated,
            _ => return,
        };
        if self
            .item_property_builders
            .get(marker)
            .is_some_and(|row| row.description != description)
            && let Some(row) = builder_row_mut(&mut self.item_property_builders, marker)
        {
            row.description = description;
        }
    }

    /// Forget the description id of the builder `receiver` when `field` is the one that holds it:
    /// the host does not read what was written, so the item's name is not known.
    pub(crate) fn forget_written_item_description(
        &mut self,
        receiver: Option<&Value>,
        field: &MethodRef,
    ) {
        let descriptor = field.descriptor.as_str();
        if field.name != "descriptionId"
            || descriptor.strip_prefix(':').unwrap_or(descriptor) != DEPENDANT_DESC
        {
            return;
        }
        let markers: Vec<String> = match receiver {
            Some(receiver) => expect_ref(receiver)
                .filter(|marker| self.item_property_builders.contains_key(*marker))
                .cloned()
                .into_iter()
                .collect(),
            // An item already built read its builder before.
            None => self
                .item_property_builders
                .keys()
                .filter(|marker| !self.constructed_items.contains(*marker))
                .cloned()
                .collect(),
        };
        for marker in markers {
            if let Some(row) = builder_row_mut(&mut self.item_property_builders, &marker) {
                row.description = Description::Unstated;
                row.mark_uncarried(uncarried::DESCRIPTION);
            }
        }
    }

    /// Whether the name component is all that `item`'s class makes of its description id: no
    /// class of the mods declares `getName(ItemStack)` or has a Mixin, and the first vanilla
    /// class is none of [`READS_ITS_ID`]. `false` for a class that was not read.
    fn only_names_itself(&self, item: &Value) -> bool {
        let Some(mut class) = jar_object::value_marker_class(item) else {
            return false;
        };
        for _ in 0..64 {
            if class.starts_with("net/minecraft/") {
                return !READS_ITS_ID.contains(&class);
            }
            if !self.mod_class_unmixed(class) {
                return false;
            }
            let Some(file) = self.linked_classes.get(class) else {
                return false;
            };
            if file.method(GET_NAME.0, GET_NAME.1).is_some() {
                return false;
            }
            class = &file.super_name;
        }
        false
    }

    /// The description id of the registered `item`, when its builder set one the declaration does
    /// not have by itself and the launch gives the item exactly that name.
    fn item_description(&self, item: &Value) -> Option<String> {
        let row = self.item_property_builders.get(expect_ref(item)?)?;
        let key = match &row.description {
            Description::Unstated => return None,
            Description::Fixed(text) => text.to_string(),
            Description::Block => {
                let (_, id) = host_ids::resource_key_parts(row.id()?)?;
                let call = MethodRef {
                    owner: entity_builder::UTIL.into(),
                    name: "makeDescriptionId".into(),
                    descriptor:
                        "(Ljava/lang/String;Lnet/minecraft/resources/Identifier;)Ljava/lang/String;"
                            .into(),
                };
                let args = [
                    Value::Ref(Some("block".into())),
                    host_ids::identifier_of_text(&id),
                ];
                match description_id::static_call(self, &call, &args)? {
                    Value::Ref(Some(text)) => text,
                    _ => return None,
                }
            }
        };
        (self.only_names_itself(item) && self.item_component_kept(item, METHODS, FIELDS))
            .then_some(key)
    }

    /// Add the name the builder record of the registered `item` gives it to its declaration.
    pub(crate) fn declare_item_description(
        &self,
        item: &Value,
        properties: &mut BTreeMap<String, String>,
    ) {
        if let Some(key) = self.item_description(item) {
            properties.insert(PROPERTY.to_owned(), component_json(&key).to_string());
        }
    }

    /// The translation key of each item name an embedder may declare, by item id. The first typed
    /// declaration of an id decides, as it is the one the game is given. A selection that changed
    /// after the registration proves none.
    pub fn declared_item_names(&self) -> BTreeMap<String, String> {
        let mut seen = BTreeSet::new();
        let mut names = BTreeMap::new();
        for entry in self.registrations() {
            let Some(RegistryDeclaration::Item { properties, .. }) = &entry.declaration else {
                continue;
            };
            if seen.insert(entry.id.as_str())
                && let Some(key) = properties
                    .get(PROPERTY)
                    .and_then(|text| translation_key(text))
                && self.item_description(&entry.value).as_ref() == Some(&key)
            {
                names.insert(entry.id.clone(), key);
            }
        }
        names
    }

    /// How many items were registered with a name their declaration states: each is one the
    /// registration did not count.
    pub fn stated_item_names(&self) -> usize {
        self.registrations()
            .iter()
            .filter(|entry| {
                matches!(&entry.declaration, Some(RegistryDeclaration::Item { properties, .. })
                    if properties.contains_key(PROPERTY))
            })
            .count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::Host;
    use crate::runtime::helper_mixins::tests::row;
    use crate::runtime::item_fuel::tests::{
        BLOCK_ITEM, builder, component_type, item, one_mixin, register, selection, set,
    };
    use crate::runtime::mixin_handlers::testing::javac;
    use crate::runtime::mixin_plugins::LaunchMixinDecisions;
    use crate::runtime::{ClassFile, GameMixins, HostKind, HostRef, Selection, content};

    const STRING: &str = "Ljava/lang/String;";

    fn block_prefix(host: &mut StdHost, builder: &Value) {
        set(host, builder, "useBlockDescriptionPrefix", "", &[]);
    }

    fn fixed(host: &mut StdHost, builder: &Value, text: &str) {
        let text = Value::Ref(Some(text.into()));
        set(host, builder, "overrideDescription", STRING, &[text]);
    }

    /// The name the last registration states, and how many it was counted for.
    fn stated(host: &StdHost) -> (Option<String>, usize) {
        let Some(RegistryDeclaration::Item { properties, .. }) =
            &host.registrations().last().unwrap().declaration
        else {
            panic!("no typed declaration: {:?}", host.unknown_host_calls());
        };
        let key = uncarried::KEYS
            .iter()
            .find_map(|(kind, key)| (*kind == uncarried::DESCRIPTION).then_some(*key));
        let counted = host
            .unknown_host_calls()
            .into_iter()
            .find_map(|(name, count)| (Some(name.as_str()) == key).then_some(count));
        let name = properties
            .get(PROPERTY)
            .map(|text| translation_key(text).unwrap());
        (name, counted.unwrap_or(0))
    }

    /// Both ways to another name are stated on both roads, and neither is counted.
    #[test]
    fn a_builders_description_id_is_the_items_name() {
        let mut host = StdHost::new();
        let shared = builder(&mut host, "deep/lamp", 1);
        block_prefix(&mut host, &shared);
        let block = item(&mut host, &shared, BLOCK_ITEM, 1);
        let key = |id: &str| host_ids::resource_key_named("minecraft:item", &format!("demo:{id}"));
        let key_type = "Lnet/minecraft/resources/ResourceKey;";
        // The constructor read the builder: a later setter is another item's.
        fixed(&mut host, &shared, "text.demo.lamp");
        set(&mut host, &shared, "setId", key_type, &[key("other")]);
        let other = item(&mut host, &shared, ITEM_CLASS, 2);
        // The last setter decides, and the item prefix is what a declaration has by itself.
        set(&mut host, &shared, "useItemDescriptionPrefix", "", &[]);
        set(&mut host, &shared, "setId", key_type, &[key("own")]);
        let own = item(&mut host, &shared, ITEM_CLASS, 3);
        for (id, item, name) in [
            ("deep/lamp", &block, Some("block.demo.deep.lamp")),
            ("other", &other, Some("text.demo.lamp")),
            ("own", &own, None),
        ] {
            register(&mut host, id, item);
            assert_eq!(stated(&host), (name.map(str::to_owned), 0), "{id}");
        }
        assert_eq!(host.unknown_host_call_count(), 0);
        assert_eq!(host.stated_item_names(), 2);
        assert_eq!(
            host.declared_item_names(),
            [
                ("demo:deep/lamp", "block.demo.deep.lamp"),
                ("demo:other", "text.demo.lamp"),
            ]
            .map(|(id, name)| (id.to_owned(), name.to_owned()))
            .into()
        );
        let files: Vec<_> = content::declarations(host.registrations())
            .iter()
            .map(|declaration| declaration.file_json())
            .collect();
        assert_eq!(
            files[0]["components"],
            serde_json::json!({ COMPONENT: { "translate": "block.demo.deep.lamp" } })
        );
        assert!(files[2].get("components").is_none());
    }

    /// `finalizeInitializer` runs after the builder's own components: the id decides the name.
    #[test]
    fn a_name_component_does_not_replace_the_description_id() {
        let mut host = StdHost::new();
        let builder = builder(&mut host, "named", 1);
        block_prefix(&mut host, &builder);
        let params = "Lnet/minecraft/core/component/DataComponentType;Ljava/lang/Object;";
        let text = Value::Host(HostRef::new(HostKind::JarObject, "demo/Text#1"));
        let args = [component_type(COMPONENT), text];
        set(&mut host, &builder, "component", params, &args);
        let item = item(&mut host, &builder, BLOCK_ITEM, 1);
        register(&mut host, "named", &item);
        assert_eq!(stated(&host), (Some("block.demo.named".into()), 0));
    }

    /// A text the host does not hold, and a class that makes more of its id, stay counted.
    #[test]
    fn an_unproven_name_is_counted() {
        for (text, declared) in [
            // `DependantName.fixed(null)`: the setter itself is counted, with the whole builder.
            (Value::Ref(None), false),
            (
                Value::Host(HostRef::new(HostKind::JarObject, "java/lang/String#1")),
                true,
            ),
        ] {
            let mut host = StdHost::new();
            let builder = builder(&mut host, "unread", 1);
            block_prefix(&mut host, &builder);
            set(&mut host, &builder, "overrideDescription", STRING, &[text]);
            let item = item(&mut host, &builder, BLOCK_ITEM, 1);
            register(&mut host, "unread", &item);
            if declared {
                assert_eq!(stated(&host), (None, 1));
            } else {
                assert!(host.registrations().last().unwrap().declaration.is_none());
                assert_eq!(host.unknown_host_call_count(), 2);
            }
            assert!(host.declared_item_names().is_empty());
        }
        for class in READS_ITS_ID.into_iter().chain(["demo/Unread"]) {
            let mut host = StdHost::new();
            let builder = builder(&mut host, "shield", 1);
            block_prefix(&mut host, &builder);
            let item = item(&mut host, &builder, class, 1);
            register(&mut host, "shield", &item);
            assert_eq!(stated(&host), (None, 1), "{class}");
            assert!(host.declared_item_names().is_empty());
            assert_eq!(host.stated_item_names(), 0);
        }
    }

    /// The two forms of a mod's own `getName`: one that takes a stack replaces the component,
    /// for the class and those that extend it. Any other is not the game's method.
    #[test]
    fn a_mods_own_get_name_is_not_the_component() {
        let Some(classes) = javac(
            "item-own-name",
            &[
                (
                    "net/minecraft/network/chat/Component.java",
                    "package net.minecraft.network.chat; public interface Component {}",
                ),
                (
                    "net/minecraft/world/item/ItemStack.java",
                    "package net.minecraft.world.item; public class ItemStack {}",
                ),
                (
                    "net/minecraft/world/item/BlockItem.java",
                    "package net.minecraft.world.item; import net.minecraft.network.chat.Component; \
                     public class BlockItem { \
                     public Component getName(ItemStack stack) { return null; } }",
                ),
                (
                    "demo/Painted.java",
                    "package demo; import net.minecraft.network.chat.Component; \
                     public class Painted extends net.minecraft.world.item.BlockItem { \
                     public Component getName(net.minecraft.world.item.ItemStack stack) { \
                     return null; } }",
                ),
                (
                    "demo/Painted2.java",
                    "package demo; public class Painted2 extends Painted {}",
                ),
                (
                    "demo/Labelled.java",
                    "package demo; public class Labelled extends net.minecraft.world.item.BlockItem \
                     { public String getName(String text) { return text; } }",
                ),
            ],
        ) else {
            return;
        };
        for (class, kept) in [
            ("demo/Painted", false),
            ("demo/Painted2", false),
            ("demo/Labelled", true),
        ] {
            let mut host = StdHost::new();
            let own = classes
                .iter()
                .filter(|(name, _)| name.starts_with("demo/"))
                .map(|(_, bytes)| ClassFile::parse(bytes).unwrap());
            host.link_classes("fixture", own).unwrap();
            let builder = builder(&mut host, "own", 1);
            block_prefix(&mut host, &builder);
            let item = item(&mut host, &builder, class, 1);
            register(&mut host, "own", &item);
            let name = kept.then(|| "block.demo.own".to_owned());
            assert_eq!(stated(&host), (name, usize::from(!kept)), "{class}");
        }
    }

    /// A Mixin of the pack on the mod's class may give it a `getName` its file does not show.
    #[test]
    fn a_mixin_on_the_mods_class_withholds_the_name() {
        let Some(classes) = javac(
            "item-mixed-class",
            &[
                (
                    "net/minecraft/world/item/BlockItem.java",
                    "package net.minecraft.world.item; public class BlockItem {}",
                ),
                (
                    "demo/Lamp.java",
                    "package demo; public class Lamp extends net.minecraft.world.item.BlockItem {}",
                ),
            ],
        ) else {
            return;
        };
        for (target, kept) in [("demo/Lamp", false), ("demo/Shade", true)] {
            let edit = ("other/LampMixin", target);
            let mut host = StdHost::new();
            host.set_launch_mixin_decisions(
                LaunchMixinDecisions::parse(&[row("early", edit)]).unwrap(),
            );
            let own = classes
                .iter()
                .filter(|(name, _)| name.starts_with("demo/"))
                .map(|(_, bytes)| ClassFile::parse(bytes).unwrap());
            host.link_classes("fixture", own).unwrap();
            let builder = builder(&mut host, "own", 1);
            block_prefix(&mut host, &builder);
            let item = item(&mut host, &builder, "demo/Lamp", 1);
            host.install_game_mixins(GameMixins::Selected(
                selection(&BTreeMap::new(), &[edit]).into(),
            ));
            register(&mut host, "own", &item);
            let name = kept.then(|| "block.demo.own".to_owned());
            assert_eq!(stated(&host), (name, usize::from(!kept)), "{target}");
        }
    }

    /// A mod's own item class is followed to its first vanilla one.
    #[test]
    fn a_mods_class_is_followed_to_its_vanilla_one() {
        let Some(classes) = javac(
            "item-description",
            &[
                (
                    "net/minecraft/world/item/ShieldItem.java",
                    "package net.minecraft.world.item; public class ShieldItem {}",
                ),
                (
                    "net/minecraft/world/item/BlockItem.java",
                    "package net.minecraft.world.item; public class BlockItem {}",
                ),
                (
                    "demo/Tower.java",
                    "package demo; public class Tower extends net.minecraft.world.item.ShieldItem {}",
                ),
                (
                    "demo/Lamp.java",
                    "package demo; public class Lamp extends net.minecraft.world.item.BlockItem {}",
                ),
                (
                    "demo/Lamp2.java",
                    "package demo; public class Lamp2 extends Lamp {}",
                ),
            ],
        ) else {
            return;
        };
        for (class, kept) in [
            ("demo/Tower", false),
            ("demo/Lamp", true),
            ("demo/Lamp2", true),
        ] {
            let mut host = StdHost::new();
            let own = classes
                .iter()
                .filter(|(name, _)| name.starts_with("demo/"))
                .map(|(_, bytes)| ClassFile::parse(bytes).unwrap());
            host.link_classes("fixture", own).unwrap();
            let builder = builder(&mut host, "own", 1);
            block_prefix(&mut host, &builder);
            let item = item(&mut host, &builder, class, 1);
            register(&mut host, "own", &item);
            let name = kept.then(|| "block.demo.own".to_owned());
            assert_eq!(stated(&host), (name, usize::from(!kept)), "{class}");
        }
    }

    /// A direct write of the field: only that builder's id is not known any more, and an item
    /// already built keeps its own. One whose receiver is not known takes every live builder's.
    #[test]
    fn a_written_field_forgets_the_description_id() {
        for descriptor in [DEPENDANT_DESC.to_owned(), format!(":{DEPENDANT_DESC}")] {
            let field = MethodRef {
                owner: ITEM_PROPERTIES_CLASS.into(),
                name: "descriptionId".into(),
                descriptor,
            };
            let mut host = StdHost::new();
            let written = builder(&mut host, "written", 1);
            let sibling = builder(&mut host, "sibling", 2);
            block_prefix(&mut host, &sibling);
            let before = item(&mut host, &written, ITEM_CLASS, 1);
            assert!(!host.forget_written_builder_field(&written, &field, Some(true)));
            let after = item(&mut host, &written, ITEM_CLASS, 2);
            let kept = item(&mut host, &sibling, ITEM_CLASS, 3);
            host.forget_unidentified_builder_field(&field);
            let lost = item(&mut host, &sibling, ITEM_CLASS, 4);
            for (id, item, name, counted) in [
                ("before", &before, None, 0),
                ("after", &after, None, 1),
                ("kept", &kept, Some("block.demo.sibling"), 1),
                ("lost", &lost, None, 2),
            ] {
                register(&mut host, id, item);
                assert_eq!(stated(&host), (name.map(str::to_owned), counted), "{id}");
            }
        }
    }

    /// Whether `demo:guarded` is declared by its block's name under `mixins`, and counted if not.
    /// `applied`: each selected Mixin and its target, which the launch itself reports.
    fn declares_name(mixins: GameMixins, applied: &[(&str, &str)]) -> bool {
        let mut host = StdHost::new();
        if matches!(mixins, GameMixins::Selected(_)) {
            let rows: Vec<_> = applied.iter().map(|&edit| row("early", edit)).collect();
            host.set_launch_mixin_decisions(LaunchMixinDecisions::parse(&rows).unwrap());
        }
        let builder = builder(&mut host, "guarded", 1);
        block_prefix(&mut host, &builder);
        let item = item(&mut host, &builder, BLOCK_ITEM, 1);
        host.install_game_mixins(mixins);
        register(&mut host, "guarded", &item);
        let (name, counted) = stated(&host);
        assert_eq!(counted, usize::from(name.is_none()));
        assert_eq!(
            host.declared_item_names().len(),
            usize::from(name.is_some())
        );
        name.is_some()
    }

    /// Only a selection known to be whole proves that nothing changes the name.
    #[test]
    fn an_unsettled_selection_withholds_the_name() {
        let selected = |selection: Selection| GameMixins::Selected(selection.into());
        let unread = |target: &str| {
            let classes: BTreeMap<String, ClassFile> = BTreeMap::new();
            let rows = [("demo/Unread", target)];
            declares_name(selected(selection(&classes, &rows)), &rows)
        };
        assert!(declares_name(GameMixins::Absent, &[]));
        assert!(!declares_name(GameMixins::Pending, &[]));
        assert!(declares_name(selected(Selection::default()), &[]));
        assert!(unread("net/minecraft/world/level/Level"));
        let owners: BTreeSet<&str> = METHODS
            .iter()
            .chain(FIELDS)
            .map(|(owner, ..)| *owner)
            .chain([entity_builder::UTIL, host_ids::IDENTIFIER])
            .collect();
        for owner in owners {
            assert!(!unread(owner), "{owner}");
        }
    }

    /// Each Mixin that may come between the setter and the item's name withholds it.
    #[test]
    fn a_mixin_on_the_way_withholds_the_name() {
        let inject = |method: &str| {
            format!(
                "@Inject(method = \"{method}\", at = @At(\"HEAD\"), cancellable = true) \
                 private void h(CallbackInfo ci) {{}}"
            )
        };
        let setter = "@Accessor(\"descriptionId\") abstract void demo$set(Object value);";
        let cases = [
            (
                ITEM_PROPERTIES_CLASS,
                inject("useBlockDescriptionPrefix"),
                false,
            ),
            (
                ITEM_PROPERTIES_CLASS,
                inject("effectiveDescriptionId"),
                false,
            ),
            (ITEM_PROPERTIES_CLASS, inject("finalizeInitializer"), false),
            (ITEM_PROPERTIES_CLASS, setter.to_owned(), false),
            (ITEM_PROPERTIES_CLASS, inject("rarity"), true),
            (entity_builder::UTIL, inject("makeDescriptionId"), false),
            (TEXT, inject("translatable"), false),
            (ITEM_CLASS, inject("<init>"), false),
            (ITEM_CLASS, inject("getUseDuration"), true),
            (ITEM_CLASS, inject("getName"), false),
            (ITEM_STACK, inject("getItemName"), false),
            (ITEM_STACK, inject("getHoverName"), false),
            (ITEM_STACK, inject("getMaxStackSize"), true),
        ];
        for (target, body, kept) in cases {
            let Some(mixins) = one_mixin("demo/Guard", target, &body, None) else {
                return;
            };
            assert_eq!(
                declares_name(mixins, &[("demo/Guard", target)]),
                kept,
                "{target} {body}"
            );
        }
    }

    /// A selection that changes after the registration takes the name back from the game: the
    /// embedder is told how many were stated, and declares none.
    #[test]
    fn a_late_selection_withholds_the_name() {
        let mut host = StdHost::new();
        let builder = builder(&mut host, "late", 1);
        block_prefix(&mut host, &builder);
        let item = item(&mut host, &builder, BLOCK_ITEM, 1);
        host.set_launch_mixin_decisions(LaunchMixinDecisions::parse(&[]).unwrap());
        host.install_game_mixins(GameMixins::Selected(Selection::default().into()));
        register(&mut host, "late", &item);
        assert_eq!(host.declared_item_names().len(), 1);
        host.note_late_selection();
        assert!(host.declared_item_names().is_empty());
        assert_eq!(host.stated_item_names(), 1);
    }

    #[test]
    fn a_neoforge_surface_states_no_name() {
        let mut host = StdHost::new();
        host.set_neoforge_game_classes_if_unset(true);
        let builder = builder(&mut host, "neo", 1);
        block_prefix(&mut host, &builder);
        let item = item(&mut host, &builder, BLOCK_ITEM, 1);
        register(&mut host, "neo", &item);
        assert_eq!(stated(&host), (None, 1));
    }

    #[test]
    fn only_this_modules_component_is_read_back() {
        assert_eq!(
            translation_key(&component_json("block.a.b").to_string()).as_deref(),
            Some("block.a.b")
        );
        for text in [
            "{}",
            "not json",
            r#""text""#,
            r#"{"translate":"a","fallback":"b"}"#,
        ] {
            assert_eq!(translation_key(text), None, "{text}");
        }
    }
}

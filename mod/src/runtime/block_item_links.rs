//! The block a registered `BlockItem` places, carried into the item's typed declaration.
//!
//! `BlockItem.<init>(Block, Item$Properties)` stores its first argument in the final field
//! `block`; `getBlock()` returns it, and `registerBlocks(map, item)` puts `block -> item` in
//! `Item.BY_BLOCK`, which `Block.asItem()` reads (26.3 `BlockItem`). The host records that
//! argument when the constructor runs (`StdHost::item_blocks`). The item's inferred declaration
//! has only its builder's settings, so without this step a `BlockItem` is a plain item that
//! places nothing.
//!
//! [`NativeJar::link_block_items`] settles the links once a jar's registrations have run, because
//! an item may be registered before its block. It writes the block's id to the declaration
//! ([`BLOCK_PROPERTY`]) only when it is exactly what the game would use; anything else is a
//! counted declaration omission, never a guess from the item's id.
//!
//! A mod that registers its item without `Items.registerItem` makes that call's write itself:
//! `item.registerBlocks(Item.BY_BLOCK, item)` (Wover's marker blocks). The map stays a counted
//! read, but the write is `block_items`' own row whatever else the map holds, so the HotSpot
//! bridge makes it with [`StdHost::block_item_put`] and [`StdHost::put_block_item`].

use super::*;

const BLOCK_ITEM: &str = "net/minecraft/world/item/BlockItem";
const BLOCK_DESC: &str = "Lnet/minecraft/world/level/block/Block;";
/// Its constructor is `BlockItem.<init>` and nothing else, and it declares neither `getBlock` nor
/// `registerBlocks` (26.3).
pub(crate) const GAME_MASTER: &str = "net/minecraft/world/item/GameMasterBlockItem";
/// `Item.BY_BLOCK`, a `HashMap` which `Item.<clinit>` stores once.
const BY_BLOCK: (&str, &str, &str) = (ITEM_CLASS, "BY_BLOCK", "Ljava/util/Map;");
/// What `HashMap.put` calls on its key. No vanilla block class has its own.
const KEY_METHODS: [(&str, &str); 2] = [("hashCode", "()I"), ("equals", "(Ljava/lang/Object;)Z")];
pub(crate) const CONSTRUCTOR: &str =
    "(Lnet/minecraft/world/level/block/Block;Lnet/minecraft/world/item/Item$Properties;)V";
const GET_BLOCK: (&str, &str) = ("getBlock", "()Lnet/minecraft/world/level/block/Block;");
const REGISTER_BLOCKS: (&str, &str) = (
    "registerBlocks",
    "(Ljava/util/Map;Lnet/minecraft/world/item/Item;)V",
);
/// The instance methods `BlockItem` places a block with. A subclass's own is behaviour the
/// declaration does not carry.
const PLACEMENT: [&str; 8] = [
    "useOn",
    "place",
    "getPlaceSound",
    "updatePlacementContext",
    "getPlacementState",
    "canPlace",
    "mustSurvive",
    "placeBlock",
];

/// The item declaration's property naming the block it places.
pub(crate) const BLOCK_PROPERTY: &str = "block";
/// The constructor's argument, or what the item's class makes of it, is not known.
pub(crate) const UNKNOWN_BLOCK: &str = "net/minecraft/core/Registry#register minecraft:item: the block the BlockItem places is not known";
/// The block is registered, but has no typed declaration an item could name.
pub(crate) const UNDECLARED_BLOCK: &str = "net/minecraft/core/Registry#register minecraft:item: the block the BlockItem places has no declaration";
/// The block is declared without its block entity (`entity_blocks.rs`): placed, it would be another,
/// plain block.
pub(crate) const ENTITY_BLOCK: &str = "net/minecraft/core/Registry#register minecraft:item: the declaration cannot carry the block entity of the block the BlockItem places";
/// Registering the item also makes it the vanilla block's `asItem()`.
pub(crate) const VANILLA_BLOCK: &str = "net/minecraft/core/Registry#register minecraft:item: the declaration cannot make the BlockItem a vanilla block's item";
/// The item's class overrides how `BlockItem` places.
pub(crate) const OWN_PLACEMENT: &str = "net/minecraft/core/Registry#register minecraft:item: the declaration cannot carry the BlockItem's own placement methods";

impl StdHost {
    /// Record the block `item` was built with. A second constructor call on one object cannot
    /// happen, so the first argument seen is the field's value.
    pub(crate) fn note_block_item(&mut self, item: &str, block: &Value) {
        self.item_blocks.insert(item.to_owned(), block.clone());
    }

    /// The registered id of the block a `BlockItem` was built with, and whether it is vanilla's;
    /// `Err` is the omission to count.
    fn placed_block(&self, block: &Value) -> Result<(String, bool), &'static str> {
        if let Some(key) = game_object::handle_key(block) {
            return key
                .strip_prefix("game/block/")
                .or_else(|| key.strip_prefix("client/block/"))
                .filter(|id| vanilla_blocks::is_vanilla_id(id))
                .map(|id| (id.to_owned(), true))
                .ok_or(UNKNOWN_BLOCK);
        }
        match self.registration_holding("minecraft:block", block) {
            Holding::Entry(entry) => match entry.declaration {
                Some(RegistryDeclaration::Block { .. })
                    // An adapter's own row says what it means.
                    if self.is_entity_block(block)
                        && self
                            .inferred_declarations
                            .contains(&format!("{}/{}", entry.registry, entry.id)) =>
                {
                    Err(ENTITY_BLOCK)
                }
                Some(RegistryDeclaration::Block { .. }) => Ok((entry.id.clone(), false)),
                _ => Err(UNDECLARED_BLOCK),
            },
            Holding::NotSeen | Holding::Unknown => Err(UNKNOWN_BLOCK),
        }
    }

    /// Whether no selected Mixin changes what `BlockItem` keeps of its constructor's block, or
    /// answers for it.
    fn block_item_exact(&self) -> bool {
        self.game_method_exact(BLOCK_ITEM, "<init>", CONSTRUCTOR)
            && self.game_method_exact(BLOCK_ITEM, GET_BLOCK.0, GET_BLOCK.1)
            && self.game_method_exact(BLOCK_ITEM, REGISTER_BLOCKS.0, REGISTER_BLOCKS.1)
            && self.game_final_field_kept(BLOCK_ITEM, "block", BLOCK_DESC)
    }

    /// The block that `item.registerBlocks(map, value)` files `item` under, if the call is
    /// `BlockItem`'s write to `Item.BY_BLOCK` of a mod's own block and its own item. Nothing is
    /// written or counted. `None` leaves the call to its route, which refuses the unknown map: a
    /// vanilla block's row (`asItem()` reads those from a table), another item's, a block or item
    /// whose constructor was not seen, or a selected Mixin that may change one of the methods or
    /// the map.
    ///
    /// The caller knows the JVM's classes and answers for what they override
    /// ([`Self::keyed_by_identity`]).
    pub fn block_item_put(&self, r: &MethodRef, item: &Value, args: &[Value]) -> Option<Value> {
        self.check_block_item_put(r, item, args).ok()
    }

    /// The same preflight with the first unmet condition for bridge diagnostics.
    /// The reason never includes mod-provided strings or values.
    pub fn check_block_item_put(
        &self,
        r: &MethodRef,
        item: &Value,
        args: &[Value],
    ) -> Result<Value, &'static str> {
        let [map, value] = args else {
            return Err("arguments");
        };
        let map = unknown_value_call(map).ok_or("missing counted map")?;
        if !matches!(r.owner.as_str(), BLOCK_ITEM | GAME_MASTER)
            || (r.name.as_str(), r.descriptor.as_str()) != REGISTER_BLOCKS
        {
            return Err("method");
        }
        if (&*map.owner, &*map.name, &*map.descriptor) != BY_BLOCK {
            return Err("different map");
        }
        if same_java_object(item, value) != Some(true) {
            return Err("item identity");
        }
        self.block_item_target(item)
    }

    /// The mod's own block `item` was built for, while no selected Mixin may change what
    /// `BlockItem` does with it.
    fn block_item_target(&self, item: &Value) -> Result<Value, &'static str> {
        let key = jar_object::object_key(item).ok_or("item key")?;
        let block = self
            .item_blocks
            .get(key)
            .ok_or("missing constructor block")?;
        jar_object::object_key(block).ok_or("block key")?;
        // A GameMasterBlockItem can also call this through BlockItem.
        if !self.block_item_exact() {
            return Err("BlockItem methods or field");
        }
        if ![("<init>", CONSTRUCTOR), GET_BLOCK, REGISTER_BLOCKS]
            .iter()
            .all(|(name, descriptor)| self.game_method_exact(GAME_MASTER, name, descriptor))
        {
            return Err("GameMasterBlockItem methods");
        }
        if !self.game_static_final_kept(BY_BLOCK.0, BY_BLOCK.1, BY_BLOCK.2) {
            return Err("BY_BLOCK initialization or field");
        }
        Ok(block.clone())
    }

    /// The block `BlockItem.registerBlocks` files the registered `item` under, when Fabric's
    /// `BlockItemTracker` calls it. The conditions are [`Self::check_block_item_put`]'s.
    pub fn check_block_item_rows(&self, item: &Value) -> Result<Value, &'static str> {
        self.block_item_target(item)
    }

    /// Whether the mod's own `block` had no row in `Item.BY_BLOCK` so far: no `BlockItem` was built
    /// for it and none was filed under it.
    pub fn block_has_no_item(&self, block: &Value) -> bool {
        !self.vanilla_rows_written()
            && self.derived_kept(derived_answers::Derived::BlockItems)
            && jar_object::object_key(block).is_some_and(|key| {
                !self.block_items.contains_key(key) && !self.own_block_given(key)
            })
            && !self
                .item_blocks
                .values()
                .any(|other| same_java_object(other, block) != Some(false))
    }

    /// Whether no selected Mixin gives one of `classes`, a block's class and its superclasses,
    /// its own `hashCode` or `equals`.
    pub fn keyed_by_identity(&self, classes: &[String]) -> bool {
        classes.iter().all(|class| self.block_key_class_kept(class))
    }

    /// Both BY_BLOCK and the block families map compare their keys by identity. A class may
    /// inherit a Mixin on its parent (Friends & Foes on Block and BlockBehaviour). Require
    /// the complete chain to be selected and inspect every member, including inherited ones.
    pub(crate) fn block_key_class_kept(&self, class: &str) -> bool {
        KEY_METHODS.iter().all(|(name, descriptor)| {
            self.game_method_untouched(class, name, descriptor, &|_| false)
        })
    }

    /// Make the write [`Self::block_item_put`] described.
    pub fn put_block_item(&mut self, item: &Value, block: &Value) {
        if let Some(block) = jar_object::object_key(block) {
            self.block_items.insert(block.to_owned(), item.clone());
        }
    }
}

impl NativeJar {
    /// Name, in each item declared from its builder, the block its `BlockItem` places. Run once
    /// a jar's registrations have all run and before its declarations are read or its verdict is
    /// given. Each pass takes only the registrations made since the last one, so running it again
    /// counts nothing twice.
    pub fn link_block_items(&self, host: &mut StdHost) {
        let first = host.block_items_linked;
        host.block_items_linked = host.registrations.len();
        let mut links = Vec::new();
        for (index, entry) in host.registrations.iter().enumerate().skip(first) {
            // An explicit adapter's row stays what it says; an opaque one declares nothing.
            if entry.registry != "minecraft:item"
                || !matches!(entry.declaration, Some(RegistryDeclaration::Item { .. }))
                || !host
                    .inferred_declarations
                    .contains(&format!("{}/{}", entry.registry, entry.id))
            {
                continue;
            }
            let Some(block) =
                jar_object::object_key(&entry.value).and_then(|item| host.item_blocks.get(item))
            else {
                continue;
            };
            let link = match self.block_item_class(&entry.value, host) {
                Some(own_placement) if host.block_item_exact() => host
                    .placed_block(block)
                    .map(|(id, vanilla)| (id, vanilla, own_placement)),
                _ => Err(UNKNOWN_BLOCK),
            };
            links.push((index, link));
        }
        for (index, link) in links {
            let (id, vanilla, own_placement) = match link {
                Ok(link) => link,
                Err(omission) => {
                    host.count_declaration_omission(omission);
                    continue;
                }
            };
            if vanilla {
                host.count_declaration_omission(VANILLA_BLOCK);
            }
            if own_placement {
                host.count_declaration_omission(OWN_PLACEMENT);
            }
            if let Some(RegistryDeclaration::Item { properties, .. }) =
                &mut host.registrations[index].declaration
            {
                properties.insert(BLOCK_PROPERTY.to_owned(), id);
            }
        }
    }

    /// Whether `item`'s class places in its own way (`Some(true)`) or as `BlockItem` does
    /// (`Some(false)`). `None` when its class chain does not lead to `BlockItem` through classes
    /// this jar or a linked one holds, or when one of them declares its own `getBlock()` or
    /// `registerBlocks(..)`: the constructor's block is then not the answer.
    fn block_item_class(&self, item: &Value, host: &StdHost) -> Option<bool> {
        const ACC_PRIVATE: u16 = 0x0002;
        let mut current = jar_object::value_marker_class(item)?.to_owned();
        let linked = Host::linked_class_table(host).cloned().unwrap_or_default();
        let mut own_placement = false;
        for _ in 0..MAX_SUPERCLASS_WALK {
            if current == BLOCK_ITEM {
                return Some(own_placement);
            }
            let class = self.classes.get(&current).or_else(|| {
                if Host::models_class(host, &current) {
                    None
                } else {
                    linked.get(&current)
                }
            });
            let class = class?;
            for method in &class.methods {
                if method.is_static() || (method.access & ACC_PRIVATE) != 0 {
                    continue;
                }
                let signature = (method.name.as_str(), method.descriptor.as_str());
                if signature == GET_BLOCK || signature == REGISTER_BLOCKS {
                    return None;
                }
                own_placement |= PLACEMENT.contains(&method.name.as_str());
            }
            if class.super_name.is_empty() || class.super_name == current {
                return None;
            }
            current = class.super_name.clone();
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn object(class: &str, serial: usize) -> Value {
        Value::Host(HostRef::new(
            HostKind::JarObject,
            format!("{class}#{serial}"),
        ))
    }

    /// `demo:thing`, a `BlockItem` built with `block`, declared from its builder.
    fn with_item(host: &mut StdHost, block: &Value) {
        let item = object(BLOCK_ITEM, 1);
        host.note_block_item(jar_object::object_key(&item).unwrap(), block);
        host.inferred_declarations
            .insert("minecraft:item/demo:thing".to_owned());
        host.registrations.push(RegistryEntry {
            registry: "minecraft:item".to_owned(),
            id: "demo:thing".to_owned(),
            value: item,
            declaration: Some(RegistryDeclaration::Item {
                template: INFERRED_ITEM_TEMPLATE.to_owned(),
                properties: BTreeMap::new(),
            }),
        });
    }

    fn with_block(host: &mut StdHost, block: &Value, typed: bool) {
        host.registrations.push(RegistryEntry {
            registry: "minecraft:block".to_owned(),
            id: "demo:thing_block".to_owned(),
            value: block.clone(),
            declaration: typed.then(|| RegistryDeclaration::Block {
                template: INFERRED_BLOCK_TEMPLATE.to_owned(),
                properties: BTreeMap::new(),
                item: true,
            }),
        });
    }

    /// The block `demo:thing` names once settled, and what was counted.
    fn settle(host: &mut StdHost) -> (Option<String>, Vec<(String, usize)>) {
        NativeJar::default().link_block_items(host);
        let block = host
            .registrations()
            .iter()
            .find(|entry| entry.id == "demo:thing")
            .and_then(|entry| match &entry.declaration {
                Some(RegistryDeclaration::Item { properties, .. }) => {
                    properties.get(BLOCK_PROPERTY).cloned()
                }
                _ => None,
            });
        (block, host.unknown_host_calls())
    }

    #[test]
    fn the_registered_block_is_named_in_either_order() {
        let block = object("demo/Ore", 2);
        for block_first in [true, false] {
            let mut host = StdHost::new();
            if block_first {
                with_block(&mut host, &block, true);
            }
            with_item(&mut host, &block);
            if !block_first {
                with_block(&mut host, &block, true);
            }
            assert_eq!(
                settle(&mut host),
                (Some("demo:thing_block".to_owned()), Vec::new())
            );
        }
    }

    #[test]
    fn a_block_that_cannot_be_named_is_counted_and_never_guessed() {
        let block = object("demo/Ore", 2);
        let unknown = |key: &str| (None, vec![(key.to_owned(), 1)]);

        // Another block is registered, but not the one the item was built with.
        let mut host = StdHost::new();
        with_block(&mut host, &object("demo/Ore", 3), true);
        with_item(&mut host, &block);
        assert_eq!(settle(&mut host), unknown(UNKNOWN_BLOCK));

        // The block's registration declares nothing the item could name.
        let mut host = StdHost::new();
        with_block(&mut host, &block, false);
        with_item(&mut host, &block);
        assert_eq!(settle(&mut host), unknown(UNDECLARED_BLOCK));

        let mut host = StdHost::new();
        with_item(&mut host, &Value::Ref(None));
        assert_eq!(settle(&mut host), unknown(UNKNOWN_BLOCK));

        // A Mixin selection that is not read yet may change `BlockItem` itself.
        let mut host = StdHost::new();
        host.install_game_mixins(GameMixins::Pending);
        with_block(&mut host, &block, true);
        with_item(&mut host, &block);
        assert_eq!(settle(&mut host), unknown(UNKNOWN_BLOCK));

        // The item's class is not one the jar or a linked jar holds.
        let mut host = StdHost::new();
        with_block(&mut host, &block, true);
        with_item(&mut host, &block);
        let item = object("demo/AbsentItem", 4);
        host.note_block_item(jar_object::object_key(&item).unwrap(), &block);
        host.registrations[1].value = item;
        assert_eq!(settle(&mut host), unknown(UNKNOWN_BLOCK));
    }

    fn call(owner: &str, name: &str, descriptor: &str) -> MethodRef {
        MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        }
    }

    /// The counted read of `Item.BY_BLOCK`, as a mod passes it.
    fn by_block() -> Value {
        unknown_value(&call(BY_BLOCK.0, BY_BLOCK.1, BY_BLOCK.2))
    }

    fn register_blocks(owner: &str) -> MethodRef {
        call(owner, REGISTER_BLOCKS.0, REGISTER_BLOCKS.1)
    }

    /// Wover's `TerrainMarkerBlock.registerItem()`: a `GameMasterBlockItem` of the mod's own,
    /// put in `BY_BLOCK` by the mod.
    #[test]
    fn a_mods_own_put_makes_its_item_the_blocks_item() {
        for owner in [BLOCK_ITEM, GAME_MASTER] {
            let mut host = StdHost::new();
            let (block, item) = (object("demo/Marker", 2), object("demo/MarkerItem", 3));
            let settings = object("net/minecraft/world/item/Item$Properties", 4);
            host.constructed_blocks
                .insert(jar_object::object_key(&block).unwrap().to_owned());
            let as_item = call(
                "net/minecraft/world/level/block/Block",
                "asItem",
                "()Lnet/minecraft/world/item/Item;",
            );
            assert_eq!(host.item_like_call(&as_item, &block, &[]), None);

            let init = call(GAME_MASTER, "<init>", CONSTRUCTOR);
            let before = host.unknown_host_call_count();
            host.invoke_instance(&init, &item, &[block.clone(), settings])
                .unwrap();
            assert_eq!(host.unknown_host_call_count(), before + 1, "still counted");
            // The constructor files nothing in the map.
            assert_eq!(host.item_like_call(&as_item, &block, &[]), None);

            let put = register_blocks(owner);
            let args = [by_block(), item.clone()];
            // Without the bridge's checks the call is refused, as before.
            assert!(matches!(
                host.invoke_instance(&put, &item, &args),
                Err(NativeError::UnknownValueUsed { .. })
            ));
            let before = host.unknown_host_call_count();
            assert_eq!(host.block_item_put(&put, &item, &args), Some(block.clone()));
            host.put_block_item(&item, &block);
            assert_eq!(
                host.item_like_call(&as_item, &block, &[]),
                Some(item.clone())
            );
            assert_eq!(host.unknown_host_call_count(), before);
        }
    }

    #[test]
    fn a_put_that_is_not_fully_known_is_left_to_its_refusal() {
        let (block, item) = (object("demo/Marker", 2), object("demo/MarkerItem", 3));
        let key = jar_object::object_key(&item).unwrap().to_owned();
        let put = register_blocks(GAME_MASTER);
        let args = [by_block(), item.clone()];
        let host = || {
            let mut host = StdHost::new();
            host.note_block_item(&key, &block);
            host
        };
        assert!(host().block_item_put(&put, &item, &args).is_some());

        // Another map, known or not, another item's row, and another class's own method.
        let other = unknown_value(&call(ITEM_CLASS, "OTHER", BY_BLOCK.2));
        for args in [
            [other, item.clone()],
            [object("java/util/HashMap", 5), item.clone()],
            [Value::Ref(None), item.clone()],
            [by_block(), object("demo/MarkerItem", 4)],
            [by_block(), Value::Ref(None)],
            [by_block(), by_block()],
        ] {
            assert_eq!(host().block_item_put(&put, &item, &args), None, "{args:?}");
        }
        let standing = register_blocks("net/minecraft/world/item/StandingAndWallBlockItem");
        assert_eq!(host().block_item_put(&standing, &item, &args), None);

        // The key: never recorded, unknown, null or vanilla's.
        assert_eq!(StdHost::new().block_item_put(&put, &item, &args), None);
        assert_eq!(
            StdHost::new().check_block_item_put(&put, &item, &args),
            Err("missing constructor block")
        );
        for key_block in [
            unknown_value(&call("demo/Blocks", "MARKER", BLOCK_DESC)),
            Value::Ref(None),
            game_object::server_value("game/block/minecraft:stone".to_owned()),
        ] {
            let mut host = StdHost::new();
            host.note_block_item(&key, &key_block);
            assert_eq!(
                host.block_item_put(&put, &item, &args),
                None,
                "{key_block:?}"
            );
        }

        // Mixins that are not read yet, or not all known.
        let mut pending = host();
        pending.install_game_mixins(GameMixins::Pending);
        assert_eq!(pending.block_item_put(&put, &item, &args), None);
        let bases = ["demo/Marker".to_owned(), BLOCK_CLASS.to_owned()];
        assert!(!pending.keyed_by_identity(&bases));
        assert!(host().keyed_by_identity(&bases));
        for class in [BLOCK_ITEM, GAME_MASTER, ITEM_CLASS, BLOCK_CLASS] {
            let mut selection =
                crate::runtime::game_mixin_gate::Selection::default().with_empty_field_stores();
            selection.mark_incomplete(&BTreeSet::from([class.to_owned()]));
            let mut host = host();
            host.install_game_mixins(GameMixins::Selected(selection.into()));
            assert_eq!(
                host.block_item_put(&put, &item, &args).is_some(),
                class == BLOCK_CLASS,
                "{class}"
            );
            assert_eq!(host.keyed_by_identity(&bases), class != BLOCK_CLASS);
        }
    }

    #[test]
    fn a_vanilla_block_is_named_by_its_own_id() {
        let mut host = StdHost::new();
        with_item(
            &mut host,
            &game_object::server_value("game/block/minecraft:stone".to_owned()),
        );
        // The item places stone, and becomes `Blocks.STONE.asItem()`, which no declaration says.
        assert_eq!(
            settle(&mut host),
            (
                Some("minecraft:stone".to_owned()),
                vec![(VANILLA_BLOCK.to_owned(), 1)]
            )
        );
    }

    #[test]
    fn an_explicit_declaration_is_left_as_it_is() {
        let block = object("demo/Ore", 2);
        let mut host = StdHost::new();
        with_block(&mut host, &block, true);
        with_item(&mut host, &block);
        host.attach_registration_declaration(
            "minecraft:item",
            "demo:thing",
            RegistryDeclaration::Item {
                template: "minecraft:paper".to_owned(),
                properties: BTreeMap::new(),
            },
        )
        .unwrap();
        assert_eq!(settle(&mut host), (None, Vec::new()));
    }
}

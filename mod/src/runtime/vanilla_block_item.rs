//! `Block.asItem()` of a vanilla block that a mod calls itself (Naturalist's
//! `Blocks.MELON.asItem()`).
//!
//! MC 26.3 (javap): the method looks its block up in `Item.BY_BLOCK` on the first call and keeps
//! the item. `Items.<clinit>` filled the map before the first entrypoint
//! (`vanilla_block_items.rs`, read from the real game), and `getOrDefault` answers `Items.AIR` for
//! a block with no row. So the answer is that table's row for as long as nothing replaces it:
//! - no selected Mixin changes the methods, the map or the field
//!   ([`StdHost::vanilla_block_items_kept`]);
//! - no `BlockItem` was built for the vanilla block. Registering one makes it the block's item
//!   (Fabric's `BlockItemTracker` calls `registerBlocks`), unless the game had asked before, which
//!   nothing here knows. So the block counts from the constructor on, registered or not;
//! - no mod read the map itself, and none registered a `BlockItem` whose class has its own
//!   `registerBlocks` or `getBlock`: either could write any row. The driver runs a
//!   `registerBlocks` that only files the mod's own blocks, and then nothing is given up.

use super::*;

const BLOCK: &str = "Lnet/minecraft/world/level/block/Block;";
const AS_ITEM: &str = "()Lnet/minecraft/world/item/Item;";
/// `BlockItem` and every class of 26.3 that extends it, with each class's `<init>` descriptor.
pub(crate) const BLOCK_ITEM_INITS: [(&str, &str); 10] = [
    (
        "net/minecraft/world/item/BannerItem",
        "(Lnet/minecraft/world/level/block/Block;Lnet/minecraft/world/level/block/Block;Lnet/minecraft/world/item/Item$Properties;)V",
    ),
    (
        "net/minecraft/world/item/BlockItem",
        "(Lnet/minecraft/world/level/block/Block;Lnet/minecraft/world/item/Item$Properties;)V",
    ),
    (
        "net/minecraft/world/item/DoubleHighBlockItem",
        "(Lnet/minecraft/world/level/block/Block;Lnet/minecraft/world/item/Item$Properties;)V",
    ),
    (
        "net/minecraft/world/item/GameMasterBlockItem",
        "(Lnet/minecraft/world/level/block/Block;Lnet/minecraft/world/item/Item$Properties;)V",
    ),
    (
        "net/minecraft/world/item/HangingSignItem",
        "(Lnet/minecraft/world/level/block/Block;Lnet/minecraft/world/level/block/Block;Lnet/minecraft/world/item/Item$Properties;)V",
    ),
    (
        "net/minecraft/world/item/PlaceOnWaterBlockItem",
        "(Lnet/minecraft/world/level/block/Block;Lnet/minecraft/world/item/Item$Properties;)V",
    ),
    (
        "net/minecraft/world/item/PlayerHeadItem",
        "(Lnet/minecraft/world/level/block/Block;Lnet/minecraft/world/level/block/Block;Lnet/minecraft/world/item/Item$Properties;)V",
    ),
    (
        "net/minecraft/world/item/ScaffoldingBlockItem",
        "(Lnet/minecraft/world/level/block/Block;Lnet/minecraft/world/item/Item$Properties;)V",
    ),
    (
        "net/minecraft/world/item/SolidBucketItem",
        "(Lnet/minecraft/world/level/block/Block;Lnet/minecraft/sounds/SoundEvent;Lnet/minecraft/world/item/Item$Properties;)V",
    ),
    (
        "net/minecraft/world/item/StandingAndWallBlockItem",
        "(Lnet/minecraft/world/level/block/Block;Lnet/minecraft/world/level/block/Block;Lnet/minecraft/core/Direction;Lnet/minecraft/world/item/Item$Properties;)V",
    ),
];

/// `BlockItem` and every class of 26.3 that extends it.
pub(crate) const BLOCK_ITEMS: [&str; 10] = [
    BLOCK_ITEM_INITS[0].0,
    BLOCK_ITEM_INITS[1].0,
    BLOCK_ITEM_INITS[2].0,
    BLOCK_ITEM_INITS[3].0,
    BLOCK_ITEM_INITS[4].0,
    BLOCK_ITEM_INITS[5].0,
    BLOCK_ITEM_INITS[6].0,
    BLOCK_ITEM_INITS[7].0,
    BLOCK_ITEM_INITS[8].0,
    BLOCK_ITEM_INITS[9].0,
];

/// What a mod may have done to vanilla's rows of `Item.BY_BLOCK`. Block ids and a flag: no Java
/// object.
#[derive(Clone, Debug, Default)]
pub(crate) struct VanillaRows {
    /// The driver reports every registered item that may write rows itself
    /// ([`StdHost::doubt_vanilla_block_items`]). The interpreter does not, so it has no answer.
    watched: bool,
    /// The vanilla blocks a mod built a `BlockItem` for.
    replaced: BTreeSet<String>,
    /// The mod's own blocks a vanilla `BlockItem` class's constructor was given, by object key.
    own_given: BTreeSet<String>,
    /// A mod's own code may have written any row.
    written: bool,
    /// A mod has the map itself.
    read: bool,
    /// A store replaced the map, so no row of any block is known, a mod's own included.
    map_replaced: bool,
}

/// The id of the vanilla block `value` stands for.
fn vanilla_block(value: &Value) -> Option<&str> {
    game_object::handle_key(value)?
        .strip_prefix("game/block/")
        .filter(|id| vanilla_blocks::is_vanilla_id(id))
}

/// Whether `class` is `BlockItem` or a class of 26.3 that extends it.
pub fn is_vanilla_block_item_class(class: &str) -> bool {
    BLOCK_ITEMS.contains(&class)
}

impl StdHost {
    /// Note the blocks a vanilla `BlockItem` constructor was given: each may lose its row.
    pub(crate) fn note_block_item_blocks(&mut self, init: &MethodRef, args: &[Value]) {
        if !is_vanilla_block_item_class(&init.owner) {
            return;
        }
        // Every one of these constructors takes its blocks first.
        let blocks = init.descriptor.matches(BLOCK).count();
        for index in 0..blocks {
            match args.get(index) {
                Some(value) if vanilla_block(value).is_some() => {
                    let id = vanilla_block(value).unwrap_or_default().to_owned();
                    self.vanilla_rows.replaced.insert(id);
                }
                // A block the mod made is no vanilla block's key, and may now have a row.
                Some(value) if jar_object::object_key(value).is_some() => {
                    let key = jar_object::object_key(value).unwrap_or_default().to_owned();
                    self.vanilla_rows.own_given.insert(key);
                }
                _ => self.vanilla_rows.written = true,
            }
        }
    }

    /// The driver calls [`Self::doubt_vanilla_block_items`] whenever it must.
    pub(crate) fn watch_vanilla_block_items(&mut self) {
        self.vanilla_rows.watched = true;
    }

    /// Any row of `Item.BY_BLOCK` may be written from here on: a mod registers an item of its own
    /// that writes rows itself.
    pub fn doubt_vanilla_block_items(&mut self) {
        self.vanilla_rows.written = true;
    }

    /// Whether a vanilla `BlockItem` constructor, counted or not, was given the mod's own block
    /// of this object key.
    pub(crate) fn own_block_given(&self, block: &str) -> bool {
        self.vanilla_rows.own_given.contains(block)
    }

    /// Whether a mod's own code may have written any row.
    pub(crate) fn vanilla_rows_written(&self) -> bool {
        self.vanilla_rows.written || self.vanilla_rows.map_replaced
    }

    /// Whether a store replaced `Item.BY_BLOCK` itself. A row kept for a mod's own block is then
    /// not the map's either.
    pub(crate) fn block_item_map_replaced(&self) -> bool {
        self.vanilla_rows.map_replaced
    }

    /// Something that names no member may have stored a new map (`derived_answers.rs`).
    pub(crate) fn note_block_item_map_replaced(&mut self) {
        self.vanilla_rows.map_replaced = true;
    }

    /// Whether a mod may have replaced the row of the vanilla block `block`. A mod that only took
    /// the map is not counted here.
    pub(crate) fn vanilla_row_replaced(&self, block: &str) -> bool {
        self.vanilla_rows_written() || self.vanilla_rows.replaced.contains(block)
    }

    /// A recipe, client frame or direct call must stop using the captured row as soon as
    /// a constructor or map write could have replaced it. Callers still check their own
    /// receiver and launch evidence.
    pub(crate) fn vanilla_block_item_id(&self, block: &str) -> Option<&'static str> {
        if self.vanilla_row_replaced(block) {
            return None;
        }
        vanilla_block_items::item_id(block)
    }

    /// Note that a mod has the map when `field` is it, or that it replaced the map.
    ///
    /// The map is a public static final field, so a read of it goes through the shim and is spelled
    /// without a `:`. Only a class tweaker's store is counted with one (`TweakSites.countedField`;
    /// `derived_answers.rs` spells a Mixin's store the same way). Its owner is the class the
    /// instruction names, which may be a mod's subclass of `Item`, so the owner is not asked: a
    /// field of this name on another class only loses answers.
    pub(crate) fn note_block_item_map_read(&mut self, field: &MethodRef) {
        if field.name == "BY_BLOCK" && field.descriptor == ":Ljava/util/Map;" {
            self.vanilla_rows.map_replaced = true;
        }
        if field.owner == ITEM_CLASS && field.name == "BY_BLOCK" {
            self.vanilla_rows.read = true;
        }
    }

    /// The item of the vanilla block `receiver`. `None` when a row may have changed, for every
    /// other receiver and in a client frame, which answers for itself.
    pub(crate) fn vanilla_as_item(&self, r: &MethodRef, receiver: &Value) -> Option<Value> {
        if r.name != "asItem"
            || r.descriptor != AS_ITEM
            || self.in_client_frame()
            || !self.vanilla_rows.watched
            || self.vanilla_rows.read
            || !self.derived_kept(derived_answers::Derived::BlockItems)
            || self.is_neoforge_game_classes()
        {
            return None;
        }
        let block = vanilla_block(receiver)?;
        let item = self.vanilla_block_item_id(block)?;
        // An entry of a mod's own under one of the two names.
        let kept = self
            .observed_registry_entry("minecraft:block", block)
            .is_none()
            && self
                .observed_registry_entry("minecraft:item", item)
                .is_none()
            && self.vanilla_block_items_kept();
        kept.then(|| game_object::server_value(format!("game/item/{item}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn as_item(host: &StdHost, block: &str) -> Option<Value> {
        let method = MethodRef {
            owner: BLOCK_CLASS.into(),
            name: "asItem".into(),
            descriptor: AS_ITEM.into(),
        };
        host.vanilla_as_item(
            &method,
            &game_object::server_value(format!("game/block/{block}")),
        )
    }

    fn block_item(host: &mut StdHost, block: Value) {
        let init = MethodRef {
            owner: "net/minecraft/world/item/BlockItem".into(),
            name: "<init>".into(),
            descriptor: "(Lnet/minecraft/world/level/block/Block;Lnet/minecraft/world/item/Item$Properties;)V".into(),
        };
        host.note_block_item_blocks(&init, &[block, Value::Ref(None)]);
    }

    #[test]
    fn changed_block_rows_stop_recipe_item_resolution() {
        let mut host = StdHost::new();
        let stone = game_object::server_value("game/block/minecraft:stone".into());
        let torch = game_object::client_value("client/block/minecraft:wall_torch".into());
        let own = Value::Host(HostRef::new(HostKind::JarObject, "demo/Block#1".to_owned()));
        let item = game_object::server_value("game/item/minecraft:apple".into());
        host.block_items
            .insert("demo/Block#1".to_owned(), item.clone());
        let id = crate::runtime::recipe_models::resolve_item_id;
        assert_eq!(id(&host, &stone).as_deref(), Some("minecraft:stone"));
        assert_eq!(id(&host, &torch).as_deref(), Some("minecraft:torch"));
        assert_eq!(id(&host, &own).as_deref(), Some("minecraft:apple"));
        block_item(&mut host, stone.clone());
        assert_eq!(id(&host, &stone), None);
        assert_eq!(id(&host, &torch).as_deref(), Some("minecraft:torch"));
        host.note_block_item_map_replaced();
        assert_eq!(id(&host, &torch), None);
        assert_eq!(id(&host, &own), None);
        assert_eq!(id(&host, &item).as_deref(), Some("minecraft:apple"));
    }

    #[test]
    fn a_replaced_map_ends_every_row_and_a_read_does_not() {
        let block = Value::Host(HostRef::new(HostKind::JarObject, "demo/Block#1".to_owned()));
        let item = Value::Host(HostRef::new(HostKind::JarObject, "demo/Item#1".to_owned()));
        let field = |owner: &str, descriptor: &str| MethodRef {
            owner: owner.into(),
            name: "BY_BLOCK".into(),
            descriptor: descriptor.into(),
        };
        let mut host = StdHost::new();
        host.watch_vanilla_block_items();
        host.constructed_blocks.insert("demo/Block#1".to_owned());
        host.block_items
            .insert("demo/Block#1".to_owned(), item.clone());
        let unfiled = Value::Host(HostRef::new(HostKind::JarObject, "demo/Block#2".to_owned()));

        let mut read = host.clone();
        read.note_state_access(&field(ITEM_CLASS, "Ljava/util/Map;"));
        assert!(read.block_has_no_item(&unfiled));
        assert_eq!(read.resolve_host_item_like_impl(&block), Some(item.clone()));
        assert!(!read.vanilla_row_replaced("minecraft:stone"));

        for owner in [ITEM_CLASS, "demo/MyItem"] {
            let mut stored = host.clone();
            stored.note_state_access(&field(owner, ":Ljava/util/Map;"));
            assert!(!stored.block_has_no_item(&unfiled), "{owner}");
            assert_eq!(stored.resolve_host_item_like_impl(&block), None, "{owner}");
            assert!(stored.vanilla_row_replaced("minecraft:stone"), "{owner}");
            assert_eq!(as_item(&stored, "minecraft:stone"), None, "{owner}");
        }

        // A reflective replacement, which names neither the map nor its class.
        let filed = Value::Host(HostRef::new(HostKind::JarObject, "demo/Block#1".to_owned()));
        let r = MethodRef {
            owner: "java/lang/reflect/Field".into(),
            name: "set".into(),
            descriptor: "(Ljava/lang/Object;Ljava/lang/Object;)V".into(),
        };
        let as_item_call = MethodRef {
            owner: "net/minecraft/world/level/ItemLike".into(),
            name: "asItem".into(),
            descriptor: AS_ITEM.into(),
        };
        assert_eq!(
            host.item_like_call(&as_item_call, &filed, &[]),
            Some(item.clone())
        );
        assert_eq!(host.resolve_host_item_like_impl(&filed), Some(item.clone()));
        host.note_state_access(&r);
        assert_eq!(host.item_like_call(&as_item_call, &filed, &[]), None);
        assert_eq!(host.resolve_host_item_like_impl(&filed), None);
    }

    #[test]
    fn a_row_is_answered_only_while_nothing_may_have_replaced_it() {
        let item = |id: &str| Some(game_object::server_value(format!("game/item/{id}")));
        let mut host = StdHost::new();
        assert_eq!(as_item(&host, "minecraft:melon"), None);
        host.watch_vanilla_block_items();
        assert_eq!(as_item(&host, "minecraft:melon"), item("minecraft:melon"));
        assert_eq!(
            as_item(&host, "minecraft:wall_torch"),
            item("minecraft:torch")
        );
        assert_eq!(as_item(&host, "minecraft:water"), item("minecraft:air"));
        assert_eq!(as_item(&host, "demo:melon"), None);

        let melon = game_object::server_value("game/block/minecraft:melon".into());
        block_item(&mut host, melon.clone());
        assert_eq!(as_item(&host, "minecraft:melon"), None);
        assert_eq!(host.resolve_host_item_like_impl(&melon), None);
        assert_eq!(as_item(&host, "minecraft:stone"), item("minecraft:stone"));

        let mut read = host.clone();
        read.note_block_item_map_read(&MethodRef {
            owner: ITEM_CLASS.into(),
            name: "BY_BLOCK".into(),
            descriptor: "Ljava/util/Map;".into(),
        });
        assert_eq!(as_item(&read, "minecraft:stone"), None);

        // A mod's own block given to any of vanilla's constructors may have that item.
        let door = Value::Host(HostRef::new(
            HostKind::JarObject,
            "demo/DoorBlock#1".to_owned(),
        ));
        assert!(host.block_has_no_item(&door));
        block_item(&mut host, door.clone());
        assert!(!host.block_has_no_item(&door));

        let mut written = host.clone();
        written.note_state_access(&MethodRef {
            owner: BLOCK_CLASS.into(),
            name: "item".into(),
            descriptor: "Lnet/minecraft/world/item/Item;".into(),
        });
        assert_eq!(as_item(&written, "minecraft:stone"), None);

        // A block nothing is known about may be any of vanilla's.
        block_item(&mut host, Value::Ref(None));
        assert_eq!(as_item(&host, "minecraft:stone"), None);
    }
}

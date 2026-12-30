//! What the host knows of the links between blocks and `BlockItem`s.
//!
//! `Block.asItem()` of a vanilla block is **counted**: 26.3's method looks the block up in
//! `Item.BY_BLOCK` and keeps the item in the block's private field `item`, and a selected Mixin on
//! a `BlockItem` constructor, on a block's `hashCode` or `equals`, or on the field can change what
//! that gives in ways no gate here proved (three rounds of review found a hole in each). The
//! table of what `Items.<clinit>` filled (`vanilla_block_items.rs`) answers only the paths that
//! read it on the integration branch already: a recipe's ingredient, an item stack and the client
//! frame's item models ([`StdHost::vanilla_block_item_id`]). `BY_BLOCK` is public and `Block.item`
//! can be made so, so code a handler anywhere in the game's own start calls may write either, and
//! no walk of one class's Mixins rules that out. Those three are therefore counted too as soon as
//! the launch selects any game Mixin, and without one they stop as soon as:
//! - a `BlockItem` was built for the vanilla block. Registering one makes it the block's item
//!   (Fabric's `BlockItemTracker` calls `registerBlocks`), unless the game had asked before, which
//!   nothing here knows. So the block counts from the constructor on, registered or not;
//! - a counted access of one of the links ended [`derived_answers::Derived::BlockItems`] (a write of
//!   `Block.item` or `BlockItem.block`, a call of `registerBlocks`, a use of the map itself);
//! - a mod's own code may have written any row, or the map was replaced.

use super::*;

const BLOCK: &str = "Lnet/minecraft/world/level/block/Block;";
/// `BlockItem` and every class of 26.3 that extends it.
const BLOCK_ITEMS: [&str; 10] = [
    "net/minecraft/world/item/BannerItem",
    "net/minecraft/world/item/BlockItem",
    "net/minecraft/world/item/DoubleHighBlockItem",
    "net/minecraft/world/item/GameMasterBlockItem",
    "net/minecraft/world/item/HangingSignItem",
    "net/minecraft/world/item/PlaceOnWaterBlockItem",
    "net/minecraft/world/item/PlayerHeadItem",
    "net/minecraft/world/item/ScaffoldingBlockItem",
    "net/minecraft/world/item/SolidBucketItem",
    "net/minecraft/world/item/StandingAndWallBlockItem",
];

/// What a mod may have done to vanilla's rows of `Item.BY_BLOCK`. Block ids and a flag: no Java
/// object.
#[derive(Clone, Debug, Default)]
pub(crate) struct VanillaRows {
    /// The vanilla blocks a mod built a `BlockItem` for.
    replaced: BTreeSet<String>,
    /// The mod's own blocks a vanilla `BlockItem` class's constructor was given, by object key.
    own_given: BTreeSet<String>,
    /// A mod's own code may have written any row.
    written: bool,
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

    /// A recipe, an item stack or a client frame must stop using the captured row as soon as a
    /// constructor, a counted write of a link or a map write could have replaced it. Callers
    /// still check their own receiver and launch evidence.
    pub(crate) fn vanilla_block_item_id(&self, block: &str) -> Option<&'static str> {
        if !matches!(*self.game_mixins, GameMixins::Absent)
            || self.vanilla_row_replaced(block)
            || !self.derived_kept(derived_answers::Derived::BlockItems)
        {
            return None;
        }
        vanilla_block_items::item_id(block)
    }

    /// Note that a mod replaced the map when `field` is it, stored with a `:`.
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
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block_item(host: &mut StdHost, block: Value) {
        let init = MethodRef {
            owner: "net/minecraft/world/item/BlockItem".into(),
            name: "<init>".into(),
            descriptor: "(Lnet/minecraft/world/level/block/Block;Lnet/minecraft/world/item/Item$Properties;)V".into(),
        };
        host.note_block_item_blocks(&init, &[block, Value::Ref(None)]);
    }

    /// The captured row is what `Items.<clinit>` stored with vanilla's code alone. With any
    /// selection of Mixins, an empty one too, nobody knows what else wrote it.
    #[test]
    fn a_vanilla_row_is_answered_only_without_game_mixins() {
        let mut host = StdHost::new();
        assert_eq!(
            host.vanilla_block_item_id("minecraft:stone"),
            Some("minecraft:stone")
        );
        for mixins in [
            GameMixins::Pending,
            GameMixins::Selected(std::sync::Arc::default()),
        ] {
            host.install_game_mixins(mixins);
            assert_eq!(host.vanilla_block_item_id("minecraft:stone"), None);
        }
    }

    fn as_item_call() -> MethodRef {
        MethodRef {
            owner: BLOCK_CLASS.into(),
            name: "asItem".into(),
            descriptor: "()Lnet/minecraft/world/item/Item;".into(),
        }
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

    /// A counted write of `Block.item` or `BlockItem.block` ends what a recipe, an item stack or a
    /// client frame reads from the link, for a vanilla block and for a mod's own.
    #[test]
    fn a_counted_write_of_a_link_ends_every_answer_read_from_it() {
        let stone = game_object::server_value("game/block/minecraft:stone".into());
        let own = Value::Host(HostRef::new(HostKind::JarObject, "demo/Block#1".to_owned()));
        let item = game_object::server_value("game/item/minecraft:apple".into());
        let id = crate::runtime::recipe_models::resolve_item_id;
        for (owner, name, descriptor) in [
            (BLOCK_CLASS, "item", ":Lnet/minecraft/world/item/Item;"),
            (
                "net/minecraft/world/item/BlockItem",
                "block",
                ":Lnet/minecraft/world/level/block/Block;",
            ),
        ] {
            let mut host = StdHost::new();
            host.constructed_blocks.insert("demo/Block#1".to_owned());
            host.block_items
                .insert("demo/Block#1".to_owned(), item.clone());
            assert_eq!(id(&host, &stone).as_deref(), Some("minecraft:stone"));
            assert_eq!(id(&host, &own).as_deref(), Some("minecraft:apple"));
            assert_eq!(
                host.resolve_host_item_like_impl(&own),
                Some(item.clone()),
                "{name}"
            );
            host.note_state_access(&MethodRef {
                owner: owner.into(),
                name: name.into(),
                descriptor: descriptor.into(),
            });
            assert_eq!(id(&host, &stone), None, "{name}");
            assert_eq!(id(&host, &own), None, "{name}");
            assert_eq!(host.resolve_host_item_like_impl(&own), None, "{name}");
            assert_eq!(host.resolve_host_item_like_impl(&stone), None, "{name}");
        }
    }

    /// Nothing answers `Block.asItem()` of a vanilla block: the call is counted.
    #[test]
    fn a_vanilla_blocks_as_item_is_not_answered() {
        let mut host = StdHost::new();
        let stone = game_object::server_value("game/block/minecraft:stone".into());
        assert_eq!(host.item_like_call(&as_item_call(), &stone, &[]), None);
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
            descriptor: "()Lnet/minecraft/world/item/Item;".into(),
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
    fn a_row_is_used_only_while_nothing_may_have_replaced_it() {
        let mut host = StdHost::new();
        let melon = game_object::server_value("game/block/minecraft:melon".into());
        let id = crate::runtime::recipe_models::resolve_item_id;
        assert_eq!(id(&host, &melon).as_deref(), Some("minecraft:melon"));
        block_item(&mut host, melon.clone());
        assert_eq!(id(&host, &melon), None);
        assert_eq!(host.resolve_host_item_like_impl(&melon), None);
        let stone = game_object::server_value("game/block/minecraft:stone".into());
        assert_eq!(id(&host, &stone).as_deref(), Some("minecraft:stone"));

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
        assert_eq!(id(&written, &stone), None);

        // A block nothing is known about may be any of vanilla's.
        block_item(&mut host, Value::Ref(None));
        assert_eq!(id(&host, &stone), None);
    }
}

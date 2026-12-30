//! When an exact answer that is derived from the state of a game object ends.
//!
//! The one rule for every answer of this kind: it stops being given as soon as any counted or
//! refused access could have changed the state it is derived from. That is a counted write of one
//! of the fields the answer reads, a counted call that is handed the object or the map and may
//! store there, and a value the host does not know stored where the answer reads. A mod's write is
//! one the game makes whether Decaf counts it, refuses it or cannot see what it stores, so
//! nothing here asks how the access ended. A count does not say whether a field was read or
//! written, nor on which object, so every access of the field ends the answer for every object.
//!
//! [`ROWS`] is the list: for each [`Derived`] answer the fields it reads and the methods of 26.3
//! that store them. An answer asks [`StdHost::derived_kept`]; the two places every counted and every
//! refused member passes through tell [`StdHost::note_state_access`]. A new answer of this kind
//! adds a row and asks, and needs nothing else.
//!
//! Some state has a mechanism of its own, older than this one, which the answers ask as well:
//! `vanilla_block_item.rs` (what a new `BlockItem` files), `block_properties_exposed` (a block's
//! builder, [`Derived::Builders`] here), `note_holder_rebinding` and a mod's own registry entry.
//!
//! What this does not see: code of a mod that never ran because an earlier refusal threw past it,
//! and a mod's Mixin, which is the question of `game_mixin_gate.rs`.

use super::*;
use crate::runtime::mixin_handlers::{self, Role, Selector};

/// The answers, by the state they are derived from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Derived {
    /// `Block.asItem()` of a vanilla block, and that a mod's block has no row in `Item.BY_BLOCK`.
    BlockItems,
    /// `ITEM.byNameCodec()` and the names in `Ingredient.CODEC`.
    ItemEntries,
    /// `Ingredient.CODEC`, both ways.
    Ingredients,
    /// `Block.defaultMapColor()`.
    Builders,
    /// The potion's `Item.craftingRemainingItem`.
    PotionRemainder,
}

impl Derived {
    const ALL: [Self; 5] = [
        Self::BlockItems,
        Self::ItemEntries,
        Self::Ingredients,
        Self::Builders,
        Self::PotionRemainder,
    ];

    fn bit(self) -> u8 {
        1 << self as u8
    }
}

/// The answers that ended, as bits. No Java object.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Ended(u8);

/// Which member a row names. The owner of a reference is the static type of the receiver, so a
/// field of a class that is not final may be named through any subclass, a mod's too.
#[derive(Clone, Copy)]
enum Member {
    /// A field by name and descriptor, under any owner.
    Field(&'static str, &'static str),
    /// A field by name, of exactly this class.
    FieldOf(&'static str, &'static str),
    /// A field by name, under any owner but this class, which declares its own field of the name
    /// and is no superclass of the one meant.
    FieldNotOf(&'static str, &'static str),
    /// Every method of this name, under any owner.
    Method(&'static str),
    /// A method by name, of exactly this class.
    MethodOf(&'static str, &'static str),
}

const REFERENCE: &str = "net/minecraft/core/Holder$Reference";
const REGISTRY: &str = "net/minecraft/core/MappedRegistry";
const DIRECT_SET: &str = "net/minecraft/core/HolderSet$Direct";
const BLOCK_CLASS: &str = "net/minecraft/world/level/block/Block";
const ITEMS: &str = "net/minecraft/world/item/Items";
/// How every refusal of a use of the unknown `BY_BLOCK` value names it
/// (`decaf.rt.Placeholders.usedText`, and the bridge's natives).
const USED_BLOCK_ITEM_MAP: &str = "unknown value from counted host call net/minecraft/world/item/Item#BY_BLOCKLjava/util/Map; was used";

const ROWS: &[(Derived, &[Member])] = &[
    (
        Derived::PotionRemainder,
        &[
            // BCLib's own two calls are counted by the accessor's names, not by the field's: the
            // bridge keeps what they do (`potion_remainder.rs`). A refused use of the accessor by
            // anyone else is an access of the field (`note_mixin_access`).
            // The builder's own field of the name is read once, by the item's constructor.
            Member::FieldNotOf(ITEM_PROPERTIES_CLASS, "craftingRemainingItem"),
            Member::FieldOf(ITEMS, "POTION"),
        ],
    ),
    (
        Derived::BlockItems,
        &[
            // `Block.asItem` keeps the item here. Only that method stores it.
            Member::Field("item", "Lnet/minecraft/world/item/Item;"),
            // What `registerBlocks` files the item under. Only the constructors store them.
            Member::Field("block", "Lnet/minecraft/world/level/block/Block;"),
            Member::Field("wallBlock", "Lnet/minecraft/world/level/block/Block;"),
            // The writers of the map: `Items`' own two helpers, and what every item runs.
            // A counted access of `BY_BLOCK` itself ends only vanilla's rows
            // (`note_block_item_map_read`), and a use of the value read ends every row
            // (`note_used_unknown_value`): the read is also how a mod passes the map to the one
            // write the bridge makes (`block_item_put.rs`).
            Member::Method("registerBlocks"),
            Member::MethodOf(ITEMS, "registerBlock"),
            Member::MethodOf(ITEMS, "registerItem"),
        ],
    ),
    (
        Derived::ItemEntries,
        &[
            // An item's name is its holder's key, and a name's item its holder's value.
            Member::Field("value", "Ljava/lang/Object;"),
            Member::FieldOf(REFERENCE, "key"),
            Member::Method("bindKey"),
            Member::Method("bindValue"),
            // `Item`'s field, which a mod's subclass may name. `Block` has its own.
            Member::FieldNotOf(BLOCK_CLASS, "builtInRegistryHolder"),
            Member::FieldOf(REGISTRY, "byLocation"),
            Member::FieldOf(REGISTRY, "byKey"),
            Member::FieldOf(REGISTRY, "byValue"),
            Member::FieldOf(REGISTRY, "byId"),
            Member::FieldOf(REGISTRY, "toId"),
        ],
    ),
    (
        Derived::Ingredients,
        &[
            Member::Field("values", "Lnet/minecraft/core/HolderSet;"),
            Member::FieldOf(DIRECT_SET, "contents"),
            Member::FieldOf(DIRECT_SET, "contentsSet"),
        ],
    ),
    (
        Derived::Builders,
        &[
            // The color is asked of the block's default state.
            Member::Field(
                "defaultBlockState",
                "Lnet/minecraft/world/level/block/state/BlockState;",
            ),
        ],
    ),
];

impl Member {
    fn is(self, r: &MethodRef) -> bool {
        // HotSpot spells a field with a `:` before its descriptor.
        let field = !r.descriptor.starts_with('(');
        let descriptor = r.descriptor.strip_prefix(':').unwrap_or(&r.descriptor);
        match self {
            Self::Field(name, desc) => field && r.name == name && descriptor == desc,
            Self::FieldOf(owner, name) => field && r.owner == owner && r.name == name,
            Self::FieldNotOf(owner, name) => field && r.owner != owner && r.name == name,
            Self::Method(name) => !field && r.name == name,
            Self::MethodOf(owner, name) => !field && r.owner == owner && r.name == name,
        }
    }
}

/// Whether `r` reaches a field or method it does not name, so that it may store anywhere.
/// `setAccessible` alone stores nothing, and neither does reading what a member is called.
fn unnamed_access(r: &MethodRef) -> bool {
    match r.owner.as_str() {
        "java/lang/Class" => {
            r.name.starts_with("getDeclaredField")
                || r.name.starts_with("getField")
                || r.name.starts_with("getDeclaredMethod")
                || r.name.starts_with("getMethod")
        }
        "java/lang/reflect/Field" => r.name.starts_with("set") && r.name != "setAccessible",
        "java/lang/reflect/Method" => r.name == "invoke",
        "java/lang/invoke/MethodHandle"
        | "java/lang/invoke/VarHandle"
        | "java/lang/invoke/MethodHandles$Lookup"
        | "sun/misc/Unsafe"
        | "jdk/internal/misc/Unsafe" => r.descriptor.starts_with('('),
        "java/util/concurrent/atomic/AtomicReferenceFieldUpdater" => true,
        _ => false,
    }
}

/// Whether the unnamed access `r` may store, so that it may have replaced a static map. Only the
/// calls known to read or look up are exempt. `Field.set` cannot store a final static field in
/// Java; it is not relied on.
fn unnamed_store(r: &MethodRef) -> bool {
    let name = r.name.as_str();
    // A field of one of these classes stores nothing.
    if !r.descriptor.starts_with('(') {
        return false;
    }
    match r.owner.as_str() {
        "java/lang/reflect/Field" => name.starts_with("set") && name != "setAccessible",
        "java/lang/reflect/Method" => name == "invoke",
        "java/lang/invoke/MethodHandle" => name.starts_with("invoke"),
        "java/lang/invoke/VarHandle" => {
            !matches!(name, "get" | "getVolatile" | "getAcquire" | "getOpaque")
        }
        // A setter's handle may be run by a call that does not name `MethodHandle`.
        "java/lang/invoke/MethodHandles$Lookup" => {
            matches!(name, "findSetter" | "findStaticSetter" | "unreflectSetter")
        }
        "sun/misc/Unsafe" | "jdk/internal/misc/Unsafe" => {
            name.starts_with("getAnd") || !name.starts_with("get")
        }
        _ => false,
    }
}

/// The member a refusal starts with: `owner#name(..)..`, or `owner#name:type`.
fn refused_member(text: &str) -> Option<MethodRef> {
    let (owner, rest) = text.split_once('#')?;
    if owner.is_empty() || !owner.contains('/') || owner.contains([' ', ':', '(']) {
        return None;
    }
    let at = rest.find(['(', ':', ' ']).unwrap_or(rest.len());
    let (name, rest) = rest.split_at(at);
    let end = match rest.as_bytes().first() {
        // What follows the type is separated by a colon or a space.
        Some(b'(') => rest.find([':', ' ']).unwrap_or(rest.len()),
        Some(b':') => rest[1..].find([':', ' ']).map_or(rest.len(), |at| at + 1),
        _ => 0,
    };
    Some(MethodRef {
        owner: owner.into(),
        name: name.into(),
        descriptor: rest[..end].into(),
    })
}

impl StdHost {
    /// Whether nothing seen so far may have changed what `answer` is derived from.
    pub(crate) fn derived_kept(&self, answer: Derived) -> bool {
        self.derived_ended.0 & answer.bit() == 0
    }

    pub(crate) fn end_derived(&mut self, answer: Derived) {
        self.derived_ended.0 |= answer.bit();
    }

    /// Any state may have changed from here on.
    fn end_every_derived(&mut self) {
        for answer in Derived::ALL {
            self.end_derived(answer);
        }
        self.expose_block_properties();
    }

    /// Code that was not read through may have run, and may have replaced the map too.
    fn end_every_unread(&mut self) {
        self.note_block_item_map_replaced();
        self.end_every_derived();
    }

    /// A mod may hold the live builder of a block, or may have stored into one.
    fn expose_block_properties(&mut self) {
        self.block_properties_exposed = true;
        self.block_properties_exposed_at = self.next_property_builder;
    }

    /// Note a counted or refused access of `r` (module docs).
    pub(crate) fn note_state_access(&mut self, r: &MethodRef) {
        if !r.owner.starts_with("net/minecraft/") && !r.owner.starts_with("java/") {
            self.note_mixin_access(&r.owner, Some(r));
        }
        self.note_member_access(r);
    }

    /// A mod used the unknown value of `member`, so it may have stored through it.
    pub fn note_used_unknown_value(&mut self, member: &MethodRef) {
        if member.owner == ITEM_CLASS && member.name == "BY_BLOCK" {
            self.end_derived(Derived::BlockItems);
        }
    }

    fn note_member_access(&mut self, r: &MethodRef) {
        self.note_block_item_map_read(r);
        // Vanilla's rows end below; a mod block's own item asks only whether the map was replaced.
        if unnamed_store(r) {
            self.note_block_item_map_replaced();
        }
        if unnamed_access(r) {
            self.end_every_derived();
            return;
        }
        for (answer, members) in ROWS {
            if members.iter().any(|member| member.is(r)) {
                self.end_derived(*answer);
            }
        }
        // A counted write of a builder's field changes that builder, and its count names none. A
        // member that gives a builder may give a block's own.
        let answered = result_descriptor(&r.descriptor);
        if if r.owner == BLOCK_PROPERTIES_CLASS {
            !r.descriptor.starts_with('(')
        } else {
            answered.strip_prefix(':').unwrap_or(answered) == BLOCK_PROPERTIES_DESC
        } {
            self.expose_block_properties();
        }
    }

    /// Note a refusal. It starts with the member the mod reached for, or, for a call through an
    /// interface that only a woven Mixin gives, names that Mixin: the game runs the accessor.
    pub fn note_refused_access(&mut self, refusal: &str) {
        // The text starts with the use, `java/util/Map#clear()V`, and names the map after it.
        if refusal.contains(USED_BLOCK_ITEM_MAP) {
            self.end_derived(Derived::BlockItems);
        }
        if let Some(rest) = refusal.strip_prefix("unwoven game interface: ") {
            match rest
                .split_whitespace()
                .find_map(|part| part.strip_prefix("mixin="))
            {
                Some(mixin) => self.note_mixin_access(&mixin.replace('.', "/"), None),
                None => self.end_every_unread(),
            }
        } else if let Some(member) = refused_member(refusal) {
            // The game makes the item, and its registration files it.
            if member.name == "<init>"
                && vanilla_block_item::is_vanilla_block_item_class(&member.owner)
            {
                self.end_derived(Derived::BlockItems);
            }
            self.note_state_access(&member);
        }
    }

    /// Note a store the bridge refused (`Bridge.putStatic`, `putField`), of the field `field`.
    /// Its refusal text has only a route number, so the bridge names the field.
    pub fn note_refused_store(&mut self, field: &MethodRef) {
        let bare = field
            .descriptor
            .strip_prefix(':')
            .unwrap_or(&field.descriptor);
        self.note_state_access(&MethodRef {
            descriptor: format!(":{bare}"),
            ..field.clone()
        });
    }

    /// Note a call through the interface `mixin` gives its targets: of the member `called`, or of
    /// any of its members. An accessor is an access of its field, and an invoker a call of its
    /// method. `mixin` may be no Mixin when a member is given.
    fn note_mixin_access(&mut self, mixin: &str, called: Option<&MethodRef>) {
        let Some(summary) = self.selected_mixin_summary(mixin) else {
            if called.is_none() {
                self.end_every_unread();
            }
            return;
        };
        let mut reached = Vec::new();
        // A member that is called and not listed is one the Mixin inherits.
        let mut unread = summary.opaque.is_some()
            || called.is_some_and(|r| {
                !summary
                    .members
                    .iter()
                    .any(|m| m.name == r.name && m.descriptor == r.descriptor)
            });
        for member in &summary.members {
            if called.is_some_and(|r| r.name != member.name || r.descriptor != member.descriptor) {
                continue;
            }
            let descriptor = match member.role {
                // The type of a getter's result or of a setter's argument. A setter's is spelled
                // as a store (`note_block_item_map_read`).
                Role::Accessor => match member.descriptor.strip_suffix(")V") {
                    Some(set) => format!(":{}", set.trim_start_matches('(')),
                    None => result_descriptor(&member.descriptor).to_owned(),
                },
                Role::Invoker => member.descriptor.clone(),
                // Not called from outside the target.
                Role::Injector(_) | Role::Shadow | Role::Initializer | Role::StaticInitializer => {
                    continue;
                }
                Role::Merged | Role::Overwrite => {
                    let e = &member.effects;
                    unread |= !e.complete() || e.cut || e.reflective();
                    let push_for = |owner: &mixin_handlers::Owner,
                                    name: &str,
                                    descriptor: &str,
                                    out: &mut Vec<MethodRef>| match owner {
                        mixin_handlers::Owner::Target => {
                            out.extend(summary.targets.iter().map(|target| MethodRef {
                                owner: target.clone(),
                                name: name.to_owned(),
                                descriptor: descriptor.to_owned(),
                            }));
                        }
                        mixin_handlers::Owner::Class(owner) => out.push(MethodRef {
                            owner: owner.clone(),
                            name: name.to_owned(),
                            descriptor: descriptor.to_owned(),
                        }),
                    };
                    for f in &e.writes {
                        push_for(&f.owner, &f.name, &format!(":{}", f.descriptor), &mut reached);
                    }
                    for f in &e.reads {
                        push_for(&f.owner, &f.name, &f.descriptor, &mut reached);
                    }
                    for c in &e.calls {
                        // An invoker's call has none.
                        let desc = if c.descriptor.is_empty() {
                            "()V"
                        } else {
                            c.descriptor.as_str()
                        };
                        push_for(&c.owner, &c.name, desc, &mut reached);
                    }
                    continue;
                }
            };
            for selector in &member.selectors {
                let Selector::Exact { name, .. } = selector else {
                    unread = true;
                    continue;
                };
                reached.extend(summary.targets.iter().map(|target| MethodRef {
                    owner: target.clone(),
                    name: name.clone(),
                    descriptor: descriptor.clone(),
                }));
            }
        }
        if unread {
            self.end_every_unread();
        }
        for member in &reached {
            self.note_member_access(member);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn member(owner: &str, name: &str, descriptor: &str) -> MethodRef {
        MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        }
    }

    fn ended(access: &MethodRef) -> Vec<Derived> {
        let mut host = StdHost::new();
        host.note_state_access(access);
        Derived::ALL
            .into_iter()
            .filter(|answer| !host.derived_kept(*answer))
            .collect()
    }

    #[test]
    fn a_counted_field_access_ends_what_is_read_from_the_field() {
        const ITEM: &str = "Lnet/minecraft/world/item/Item;";
        const BLOCK: &str = "Lnet/minecraft/world/level/block/Block;";
        for (owner, name, descriptor) in [
            ("net/minecraft/world/level/block/Block", "item", ITEM),
            ("net/minecraft/world/item/BlockItem", "block", BLOCK),
            // HotSpot's spelling, through a mod's subclass.
            (
                "demo/MyItem",
                "block",
                ":Lnet/minecraft/world/level/block/Block;",
            ),
        ] {
            assert_eq!(
                ended(&member(owner, name, descriptor)),
                [Derived::BlockItems]
            );
        }
        assert_eq!(
            ended(&member(REFERENCE, "value", "Ljava/lang/Object;")),
            [Derived::ItemEntries]
        );
        assert_eq!(
            ended(&member(
                "net/minecraft/world/item/crafting/Ingredient",
                "values",
                "Lnet/minecraft/core/HolderSet;"
            )),
            [Derived::Ingredients]
        );
        // Reading the map ends vanilla's rows alone, and an unrelated member nothing.
        assert!(ended(&member(ITEM_CLASS, "BY_BLOCK", "Ljava/util/Map;")).is_empty());
        let other = member("net/minecraft/world/item/ItemStack", "getCount", "()I");
        assert!(ended(&other).is_empty());
    }

    /// The setter BCLib's lowered call counts is not an access of the field: the bridge has the
    /// value it stored.
    #[test]
    fn an_access_of_the_remainder_ends_it_and_bclibs_counted_setter_does_not() {
        const TEMPLATE: &str = "Lnet/minecraft/world/item/ItemStackTemplate;";
        for (owner, name, descriptor) in [
            (ITEM_CLASS, "craftingRemainingItem", TEMPLATE.to_owned()),
            (
                "demo/MyItem",
                "craftingRemainingItem",
                format!(":{TEMPLATE}"),
            ),
            (
                ITEMS,
                "POTION",
                ":Lnet/minecraft/world/item/Item;".to_owned(),
            ),
        ] {
            assert_eq!(
                ended(&member(owner, name, &descriptor)),
                [Derived::PotionRemainder],
                "{owner}#{name}"
            );
        }
        let set = format!("({TEMPLATE})V");
        assert!(ended(&member(ITEM_CLASS, "bcl_setCraftingRemainingItem", &set)).is_empty());
        let get = format!("(){TEMPLATE}");
        assert!(ended(&member(ITEM_CLASS, "getCraftingRemainder", &get)).is_empty());
        let builder = member(ITEM_PROPERTIES_CLASS, "craftingRemainingItem", TEMPLATE);
        assert!(ended(&builder).is_empty());
    }

    #[test]
    fn the_holder_field_is_matched_under_a_mods_item_class() {
        const HOLDER: &str = "Lnet/minecraft/core/Holder$Reference;";
        for owner in [
            ITEM_CLASS,
            "demo/MyItem",
            "net/minecraft/world/item/BlockItem",
        ] {
            for descriptor in [HOLDER.to_owned(), format!(":{HOLDER}")] {
                let access = member(owner, "builtInRegistryHolder", &descriptor);
                assert_eq!(ended(&access), [Derived::ItemEntries], "{owner}");
            }
        }
        // `Block`'s own field, and the method of the name.
        assert!(ended(&member(BLOCK_CLASS, "builtInRegistryHolder", HOLDER)).is_empty());
        let method = format!("(){HOLDER}");
        assert!(ended(&member("demo/MyItem", "builtInRegistryHolder", &method)).is_empty());
    }

    #[test]
    fn an_unnamed_store_ends_a_mod_blocks_item() {
        let replaced = |owner: &str, name: &str| {
            let mut host = StdHost::new();
            host.note_state_access(&member(owner, name, "()V"));
            host.block_item_map_replaced()
        };
        for (owner, name) in [
            ("java/lang/reflect/Field", "set"),
            ("java/lang/reflect/Method", "invoke"),
            ("java/lang/invoke/MethodHandle", "invokeExact"),
            ("java/lang/invoke/VarHandle", "set"),
            ("java/lang/invoke/VarHandle", "getAndSet"),
            ("java/lang/invoke/MethodHandles$Lookup", "unreflectSetter"),
            ("sun/misc/Unsafe", "putObject"),
            ("jdk/internal/misc/Unsafe", "compareAndSetReference"),
            ("sun/misc/Unsafe", "getAndSetObject"),
        ] {
            assert!(replaced(owner, name), "{owner}#{name}");
        }
        for (owner, name) in [
            ("java/lang/Class", "getDeclaredField"),
            ("java/lang/reflect/Field", "setAccessible"),
            ("java/lang/invoke/VarHandle", "get"),
            ("java/lang/invoke/MethodHandles$Lookup", "findVirtual"),
            ("sun/misc/Unsafe", "getObject"),
        ] {
            assert!(!replaced(owner, name), "{owner}#{name}");
        }
        // A refusal of the call does the same.
        let mut host = StdHost::new();
        host.note_refused_access(
            "java/lang/reflect/Field#set(Ljava/lang/Object;Ljava/lang/Object;)V refused",
        );
        assert!(host.block_item_map_replaced());
        // So does an interface of code that was not read.
        let mut host = StdHost::new();
        host.note_refused_access("unwoven game interface: demo/Iface");
        assert!(host.block_item_map_replaced());
    }

    #[test]
    fn a_refused_use_of_the_map_ends_the_block_item_answers() {
        let used = |text: &str| {
            let mut host = StdHost::new();
            host.note_refused_access(text);
            !host.derived_kept(Derived::BlockItems)
        };
        for site in ["java/util/Map#clear()V: ", "ifnonnull: ", ""] {
            assert!(used(&format!("{site}{USED_BLOCK_ITEM_MAP}")), "{site}");
        }
        // The answer of the one supported write, and another field of the class.
        for call in ["BY_BLOCK.put(..)", "OTHERLjava/util/Map;"] {
            assert!(!used(&format!(
                "java/lang/Object#hashCode()I: unknown value from counted host call \
                 net/minecraft/world/item/Item#{call} was used"
            )));
        }
    }

    #[test]
    fn a_refused_store_ends_what_is_read_from_the_field() {
        for descriptor in ["Ljava/util/Map;", ":Ljava/util/Map;"] {
            let mut host = StdHost::new();
            host.note_refused_store(&member(ITEM_CLASS, "BY_BLOCK", descriptor));
            assert!(host.block_item_map_replaced(), "{descriptor}");
        }
        let mut host = StdHost::new();
        host.note_refused_store(&member(
            "net/minecraft/world/level/block/Block",
            "item",
            "Lnet/minecraft/world/item/Item;",
        ));
        assert!(!host.derived_kept(Derived::BlockItems));
        assert!(!host.block_item_map_replaced());
    }

    #[test]
    fn refusals_reflection_and_a_used_map_end_answers() {
        let mut host = StdHost::new();
        host.note_refused_access(
            "net/minecraft/world/level/block/Block#item:Lnet/minecraft/world/item/Item; refused",
        );
        assert!(!host.derived_kept(Derived::BlockItems));
        assert!(host.derived_kept(Derived::ItemEntries));

        let mut host = StdHost::new();
        host.note_used_unknown_value(&member(ITEM_CLASS, "BY_BLOCK", "Ljava/util/Map;"));
        assert!(!host.derived_kept(Derived::BlockItems));

        assert_eq!(
            ended(&member(
                "java/lang/reflect/Field",
                "set",
                "(Ljava/lang/Object;Ljava/lang/Object;)V"
            )),
            Derived::ALL
        );
    }

    #[test]
    fn nb1_multi_target_merged_mixin_notifies_all_targets() {
        let mut host = StdHost::new();
        let mut effects = mixin_handlers::Effects::default();
        effects.writes.insert(mixin_handlers::FieldKey {
            owner: mixin_handlers::Owner::Target,
            name: "craftingRemainingItem".into(),
            descriptor: "Lnet/minecraft/world/item/ItemStackTemplate;".into(),
        });
        let summary = mixin_handlers::MixinSummary {
            mixin: "demo/MultiTarget".into(),
            targets: vec!["demo/Other".into(), crate::runtime::ITEM_CLASS.into()],
            interfaces: vec![],
            added_fields: vec![],
            mutable: vec![],
            members: vec![mixin_handlers::MemberSummary {
                name: "demo$write".into(),
                descriptor: "()V".into(),
                access: 0x0001,
                role: Role::Merged,
                selectors: vec![],
                points: vec![],
                cancellable: false,
                effects,
            }],
            opaque: None,
        };
        host.install_game_mixins(crate::runtime::GameMixins::Selected(std::sync::Arc::new(
            crate::runtime::game_mixin_gate::Selection::with_summary(summary),
        )));
        assert!(host.derived_kept(Derived::PotionRemainder));
        let called = member("demo/MultiTarget", "demo$write", "()V");
        host.note_mixin_access("demo/MultiTarget", Some(&called));
        assert!(!host.derived_kept(Derived::PotionRemainder));
    }
}

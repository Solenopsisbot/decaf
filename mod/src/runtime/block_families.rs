//! Vanilla 26.3's `BlockFamilies.getFamily` and `BlockFamily.get`, for the blocks a `Blocks`
//! constant holds.
//!
//! `getFamily` (javap: 0..12) is `MAP.get(block)`. The private static `MAP` is a `HashMap` that
//! only `familyBuilder` writes: `<clinit>` calls it once per base block, and a second call for one
//! block throws. `BlockFamily.get` (0..13) is `variants.get(variant)`, a `HashMap` that only the
//! family's own builder fills. So both answers are the constants `<clinit>` names.
//!
//! `block_families_26_3.tsv` is that `<clinit>`, evaluated from its bytecode: one row per
//! `familyBuilder(Blocks.X)`, then `VARIANT=FIELD` for every entry the builder calls after it put.
//! Each builder method's own body says which variants it puts (`sign` puts two). `<clinit>` also
//! makes families for the copper, wool and concrete collections. `Blocks` has no constant for any
//! of those blocks, so they are not answered here, not even with `null`.

use std::collections::HashMap;
use std::sync::LazyLock;

use crate::runtime::host_ref::HostKind;
use crate::runtime::{BLOCK_CLASS, Host, StdHost, Value};

/// A family's key: this, then its base block's id.
pub(crate) const PREFIX: &str = "game/block-family/";
pub(crate) const FAMILY: &str = "net/minecraft/data/BlockFamily";
const FAMILIES: &str = "net/minecraft/data/BlockFamilies";
const BUILDER: &str = "net/minecraft/data/BlockFamily$Builder";
const VARIANT: &str = "net/minecraft/data/BlockFamily$Variant";
const BLOCK: &str = "minecraft:block";
const TABLE: &str = crate::runtime::vendored_block_families_26_3_tsv::VENDORED_DATA;

/// The classes of block looked up here. The last two extend `Block` directly, `Block` extends
/// `BlockBehaviour`, and none of the four declares `equals` or `hashCode`: `MAP` compares them by
/// identity. A block of any other class is counted, since its superclasses were not read.
const KEY_CLASSES: [&str; 3] = [
    BLOCK_CLASS,
    "net/minecraft/world/level/block/RotatedPillarBlock",
    "net/minecraft/world/level/block/NetherrackBlock",
];

/// `BlockFamily$Variant`'s constants, in declaration order.
const VARIANTS: [&str; 29] = [
    "BUTTON",
    "CARPET",
    "CHISELED",
    "CRACKED",
    "CUT",
    "DOOR",
    "CUSTOM_FENCE",
    "FENCE",
    "CUSTOM_FENCE_GATE",
    "FENCE_GATE",
    "CUSTOM_HANGING_SIGN",
    "HANGING_SIGN",
    "LOG",
    "STRIPPED_LOG",
    "MOSAIC",
    "SIGN",
    "SLAB",
    "STAIRS",
    "PRESSURE_PLATE",
    "POLISHED",
    "TRAPDOOR",
    "WALL",
    "WALL_SIGN",
    "CUSTOM_WALL_HANGING_SIGN",
    "WALL_HANGING_SIGN",
    "BRICKS",
    "COBBLED",
    "TILES",
    "PILLAR",
];

/// The `VARIANT=FIELD` cells of each base block, by its `Blocks` constant.
fn families() -> &'static HashMap<&'static str, Vec<(&'static str, &'static str)>> {
    static ROWS: LazyLock<HashMap<&'static str, Vec<(&'static str, &'static str)>>> =
        LazyLock::new(|| {
            TABLE
                .lines()
                .filter_map(|line| {
                    let mut cells = line.split('\t');
                    let base = cells.next()?;
                    Some((
                        base,
                        cells.filter_map(|cell| cell.split_once('=')).collect(),
                    ))
                })
                .collect()
        });
    &ROWS
}

/// The id `value` names after `prefix`, when it is a registry object's handle and `Blocks` has a
/// constant for that id.
fn constant_id<'a>(value: &'a Value, prefix: &str) -> Option<(&'a str, &'static str)> {
    let Value::Host(handle) = value else {
        return None;
    };
    if handle.kind() != HostKind::GameRegistryObject {
        return None;
    }
    let id = handle.key().strip_prefix(prefix)?;
    Some((id, crate::runtime::vanilla_blocks::id_field(id)?))
}

impl StdHost {
    /// `BlockFamilies.getFamily(block)`: the family, or Java's `null` for a block that is the base
    /// of none. `None`, which the caller counts, when that is not proven. The caller must also know
    /// that nothing called `familyBuilder` since `<clinit>`: Fabric's data generation API makes it
    /// public for every mod.
    pub fn block_family(&self, block: &Value) -> Option<Value> {
        match self.family_lookup(block) {
            Ok(value) => Some(value),
            Err(reason) => {
                // The caller still counts the unavailable method. Distinguish this failure
                // from an exact null, without printing any unverified mod argument.
                static FIRST: std::sync::Once = std::sync::Once::new();
                FIRST.call_once(|| {
                    let key = constant_id(block, "game/block/").map_or("?", |(id, _)| id);
                    eprintln!("decaf: BlockFamilies.getFamily declined for {key}: {reason}");
                });
                None
            }
        }
    }

    fn family_lookup(&self, block: &Value) -> Result<Value, &'static str> {
        let (id, field) = constant_id(block, "game/block/").ok_or("not a vanilla block")?;
        if !self.block_families_kept() {
            return Err("unverified family classes");
        }
        self.check_family_key(id)?;
        Ok(if families().contains_key(field) {
            crate::runtime::game_object::server_value(format!("{PREFIX}{id}"))
        } else {
            Value::Ref(None)
        })
    }

    /// `family.get(BlockFamily.Variant.<variant>)` of a family [`Self::block_family`] answered:
    /// the block, or `null` for a variant the family lacks. `None` when not proven.
    pub fn block_family_member(&self, family: &Value, variant: &str) -> Option<Value> {
        let (_, field) = constant_id(family, PREFIX)?;
        let members = families().get(field)?;
        if !VARIANTS.contains(&variant) || !self.block_families_kept() {
            return None;
        }
        let Some((_, member)) = members.iter().find(|(name, _)| *name == variant) else {
            return Some(Value::Ref(None));
        };
        let id = crate::runtime::vanilla_blocks::field_id(member)?;
        self.observed_registry_entry(BLOCK, &id)
            .is_none()
            .then(|| crate::runtime::game_object::server_value(format!("game/block/{id}")))
    }

    /// Whether the families are the ones 26.3 makes: no selected Mixin targets any of the four
    /// classes, whatever it does there. No Mixin of the 198-jar 26.3 pack does.
    fn block_families_kept(&self) -> bool {
        !self.is_neoforge_game_classes()
            && [FAMILIES, FAMILY, BUILDER, VARIANT]
                .iter()
                .all(|class| self.game_class_untargeted(class))
    }

    /// Whether `MAP` finds the vanilla block `id` by identity: its class is one of [`KEY_CLASSES`],
    /// no Mixin gives it an `equals` or `hashCode`, and the run saw no other block registered as
    /// `id`.
    fn check_family_key(&self, id: &str) -> Result<(), &'static str> {
        let class = crate::runtime::vanilla_blocks::block_class(id).ok_or("unknown class")?;
        if !KEY_CLASSES.contains(&class) {
            return Err("unsupported class");
        }
        if !self.game_block_class_exact(id) {
            return Err("unverified Blocks field");
        }
        if self.observed_registry_entry(BLOCK, id).is_some() {
            return Err("registered again");
        }
        for owner in [
            class,
            BLOCK_CLASS,
            "net/minecraft/world/level/block/state/BlockBehaviour",
        ] {
            if !self.block_key_class_kept(owner) {
                return Err("hashCode or equals unverified");
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::{GameMixins, HostRef, Selection};
    use std::collections::{BTreeMap, BTreeSet};

    fn block(field: &str) -> Value {
        let id = crate::runtime::vanilla_blocks::field_id(field).unwrap();
        crate::runtime::game_object::server_value(format!("game/block/{id}"))
    }

    fn answers_stone(host: &StdHost) -> bool {
        host.block_family(&block("STONE")).is_some()
    }

    #[test]
    fn the_table_names_only_blocks_constants_and_variants() {
        assert_eq!(TABLE.lines().count(), 61);
        assert_eq!(families().len(), 61);
        for (base, members) in families() {
            assert!(crate::runtime::vanilla_blocks::is_field(base), "{base}");
            let id = crate::runtime::vanilla_blocks::field_id(base).unwrap();
            let class = crate::runtime::vanilla_blocks::block_class(&id).unwrap();
            assert!(KEY_CLASSES.contains(&class), "{base}: {class}");
            let names: BTreeSet<_> = members.iter().map(|(variant, _)| variant).collect();
            assert_eq!(names.len(), members.len(), "{base}");
            for (variant, field) in members {
                assert!(VARIANTS.contains(variant), "{base} {variant}");
                assert!(crate::runtime::vanilla_blocks::is_field(field), "{base} {field}");
            }
        }
        assert_eq!(families().values().map(Vec::len).sum::<usize>(), 350);
    }

    /// The 40 lookups of Stoneworks' `ModBlockFamilies.<clinit>`, in order, each with the stairs,
    /// slab and wall it reads from the family (`-` is `null`), or no family at all.
    #[test]
    fn stoneworks_lookups_answer_the_vanilla_families() {
        const CALLS: &str = "\
STONE STONE_STAIRS STONE_SLAB -
COBBLESTONE COBBLESTONE_STAIRS COBBLESTONE_SLAB COBBLESTONE_WALL
MOSSY_COBBLESTONE MOSSY_COBBLESTONE_STAIRS MOSSY_COBBLESTONE_SLAB MOSSY_COBBLESTONE_WALL
STONE_BRICKS STONE_BRICK_STAIRS STONE_BRICK_SLAB STONE_BRICK_WALL
MOSSY_STONE_BRICKS MOSSY_STONE_BRICK_STAIRS MOSSY_STONE_BRICK_SLAB MOSSY_STONE_BRICK_WALL
SMOOTH_STONE
ANDESITE ANDESITE_STAIRS ANDESITE_SLAB ANDESITE_WALL
POLISHED_ANDESITE POLISHED_ANDESITE_STAIRS POLISHED_ANDESITE_SLAB -
GRANITE GRANITE_STAIRS GRANITE_SLAB GRANITE_WALL
POLISHED_GRANITE POLISHED_GRANITE_STAIRS POLISHED_GRANITE_SLAB -
DIORITE DIORITE_STAIRS DIORITE_SLAB DIORITE_WALL
POLISHED_DIORITE POLISHED_DIORITE_STAIRS POLISHED_DIORITE_SLAB -
DEEPSLATE - - -
COBBLED_DEEPSLATE COBBLED_DEEPSLATE_STAIRS COBBLED_DEEPSLATE_SLAB COBBLED_DEEPSLATE_WALL
DEEPSLATE_BRICKS DEEPSLATE_BRICK_STAIRS DEEPSLATE_BRICK_SLAB DEEPSLATE_BRICK_WALL
POLISHED_DEEPSLATE POLISHED_DEEPSLATE_STAIRS POLISHED_DEEPSLATE_SLAB POLISHED_DEEPSLATE_WALL
DEEPSLATE_TILES DEEPSLATE_TILE_STAIRS DEEPSLATE_TILE_SLAB DEEPSLATE_TILE_WALL
CALCITE
TUFF TUFF_STAIRS TUFF_SLAB TUFF_WALL
TUFF_BRICKS TUFF_BRICK_STAIRS TUFF_BRICK_SLAB TUFF_BRICK_WALL
POLISHED_TUFF POLISHED_TUFF_STAIRS POLISHED_TUFF_SLAB POLISHED_TUFF_WALL
BASALT
SMOOTH_BASALT
BLACKSTONE BLACKSTONE_STAIRS BLACKSTONE_SLAB BLACKSTONE_WALL
POLISHED_BLACKSTONE_BRICKS POLISHED_BLACKSTONE_BRICK_STAIRS POLISHED_BLACKSTONE_BRICK_SLAB POLISHED_BLACKSTONE_BRICK_WALL
POLISHED_BLACKSTONE POLISHED_BLACKSTONE_STAIRS POLISHED_BLACKSTONE_SLAB POLISHED_BLACKSTONE_WALL
NETHERRACK
NETHER_BRICKS NETHER_BRICK_STAIRS NETHER_BRICK_SLAB NETHER_BRICK_WALL
END_STONE - - -
END_STONE_BRICKS END_STONE_BRICK_STAIRS END_STONE_BRICK_SLAB END_STONE_BRICK_WALL
PURPUR_BLOCK PURPUR_STAIRS PURPUR_SLAB -
PRISMARINE PRISMARINE_STAIRS PRISMARINE_SLAB PRISMARINE_WALL
PRISMARINE_BRICKS PRISMARINE_BRICK_STAIRS PRISMARINE_BRICK_SLAB -
DARK_PRISMARINE DARK_PRISMARINE_STAIRS DARK_PRISMARINE_SLAB -
SANDSTONE SANDSTONE_STAIRS SANDSTONE_SLAB SANDSTONE_WALL
CUT_SANDSTONE - CUT_SANDSTONE_SLAB -
RED_SANDSTONE RED_SANDSTONE_STAIRS RED_SANDSTONE_SLAB RED_SANDSTONE_WALL
CUT_RED_SANDSTONE - CUT_RED_SANDSTONE_SLAB -
QUARTZ_BLOCK QUARTZ_STAIRS QUARTZ_SLAB -
QUARTZ_BRICKS";
        assert_eq!(CALLS.lines().count(), 40);
        let host = StdHost::new();
        for call in CALLS.lines() {
            let mut words = call.split(' ');
            let base = words.next().unwrap();
            let family = host.block_family(&block(base)).unwrap();
            let members: Vec<&str> = words.collect();
            if members.is_empty() {
                assert_eq!(family, Value::Ref(None), "{base}");
                continue;
            }
            let Value::Host(handle) = &family else {
                panic!("{base}: {family:?}");
            };
            assert_eq!(handle.kind(), HostKind::GameRegistryObject);
            assert_eq!(handle.class(), Some(FAMILY));
            assert!(handle.canonical());
            assert_eq!(host.block_family(&block(base)).unwrap(), family);
            for (variant, member) in ["STAIRS", "SLAB", "WALL"].into_iter().zip(members) {
                let expected = match member {
                    "-" => Value::Ref(None),
                    field => block(field),
                };
                assert_eq!(
                    host.block_family_member(&family, variant),
                    Some(expected),
                    "{base} {variant}"
                );
            }
        }
        assert_eq!(host.unknown_host_call_count(), 0);
    }

    #[test]
    fn an_unproven_family_is_not_answered() {
        let host = StdHost::new();
        let own = Value::Host(HostRef::new(
            HostKind::JarObject,
            format!("{BLOCK_CLASS}#91"),
        ));
        for (value, why) in [
            (Value::Ref(None), "null"),
            (own.clone(), "a mod's block"),
            (
                Value::Ref(Some("game/block/minecraft:stone".into())),
                "text",
            ),
            (
                crate::runtime::game_object::server_value("game/item/minecraft:stone".into()),
                "an item",
            ),
            (
                crate::runtime::game_object::server_value("game/block/minecraft:white_wool".into()),
                "a collection's block, which has a family",
            ),
            (
                crate::runtime::game_object::server_value("game/block/minecraft:cut_copper".into()),
                "a collection's block, which has a family",
            ),
            (
                block("STONE_STAIRS"),
                "a class whose superclasses were not read",
            ),
        ] {
            assert_eq!(host.block_family(&value), None, "{why}");
        }

        assert_eq!(host.family_lookup(&own), Err("not a vanilla block"));
        assert_eq!(
            host.family_lookup(&block("STONE_STAIRS")),
            Err("unsupported class")
        );
        assert_eq!(
            host.family_lookup(&block("SMOOTH_STONE")),
            Ok(Value::Ref(None))
        );
        let family = host.block_family(&block("STONE")).unwrap();
        for variant in ["", "stairs", "VERTICAL_SLAB"] {
            assert_eq!(host.block_family_member(&family, variant), None);
        }
        let forged = crate::runtime::game_object::server_value(format!("{PREFIX}minecraft:smooth_stone"));
        for value in [forged, block("STONE"), own.clone(), Value::Ref(None)] {
            assert_eq!(host.block_family_member(&value, "SLAB"), None);
        }

        // Another block registered as the base, then as a member.
        let mut host = StdHost::new();
        host.record_observed_registry(BLOCK, "minecraft:stone_slab".to_owned(), own.clone());
        assert!(answers_stone(&host));
        assert_eq!(host.block_family_member(&family, "SLAB"), None);
        assert_eq!(
            host.block_family_member(&family, "STAIRS"),
            Some(block("STONE_STAIRS"))
        );
        host.record_observed_registry(BLOCK, "minecraft:stone".to_owned(), own);
        assert!(!answers_stone(&host));

        let mut host = StdHost::new();
        host.set_neoforge_game_classes_if_unset(true);
        assert!(!answers_stone(&host));
        assert_eq!(host.block_family_member(&family, "SLAB"), None);
    }

    /// Friends & Foes' shape: an empty Mixin on `Block` extends an empty one on `BlockBehaviour`.
    /// The general gate refuses the child. The key check reads both, so only an `equals` or
    /// `hashCode` in one of them, a parent that is not selected or a config plugin withholds.
    #[test]
    fn a_family_key_reads_a_mixin_through_the_mixin_it_extends() {
        const BEHAVIOUR: &str = "net/minecraft/world/level/block/state/BlockBehaviour";
        const HASH: &str = "public int hashCode() { return 1; }";
        const EQUALS: &str = "public boolean equals(Object other) { return true; }";
        // Not a class of the key, so only the walk from the child can find the parent's method.
        const ELSEWHERE: &str = "net/minecraft/world/level/block/SlabBlock";
        let sources: Vec<(String, String)> = [
            ("Parent", BEHAVIOUR, "", ""),
            ("HashParent", ELSEWHERE, "", HASH),
            ("EqualsParent", ELSEWHERE, "", EQUALS),
            ("Child", BLOCK_CLASS, "extends Parent", ""),
            ("HashChild", BLOCK_CLASS, "extends Parent", HASH),
            ("ChildOfHash", BLOCK_CLASS, "extends HashParent", ""),
            ("ChildOfEquals", BLOCK_CLASS, "extends EqualsParent", ""),
        ]
        .into_iter()
        .map(|(name, target, extends, body)| {
            let target = target.replace('/', ".");
            (
                format!("demo/{name}.java"),
                format!(
                    "package demo; import org.spongepowered.asm.mixin.*; \
                     @Mixin(targets = \"{target}\") public abstract class {name} {extends} {{ {body} }}"
                ),
            )
        })
        .collect();
        let sources: Vec<(&str, &str)> = sources
            .iter()
            .map(|(path, body)| (path.as_str(), body.as_str()))
            .collect();
        let Some(classes) = crate::runtime::mixin_handlers::testing::javac("block-key-chain", &sources)
        else {
            return;
        };
        let classes: BTreeMap<String, crate::runtime::ClassFile> = classes
            .into_iter()
            .map(|(name, bytes)| (name, crate::runtime::ClassFile::parse(&bytes).unwrap()))
            .collect();
        let build = |mixins: &[(&str, &str)]| {
            let rows: BTreeMap<String, BTreeSet<String>> = mixins
                .iter()
                .map(|(name, target)| (format!("demo/{name}"), [(*target).to_owned()].into()))
                .collect();
            Selection::build(&rows, vec![], &|class| classes.get(class))
        };
        let answers = |selection: Selection| {
            let mut host = StdHost::new();
            host.install_game_mixins(GameMixins::Selected(selection.into()));
            let keyed = host.keyed_by_identity(&[BLOCK_CLASS.to_owned(), BEHAVIOUR.to_owned()]);
            assert_eq!(answers_stone(&host), keyed);
            // The general gate still refuses every Mixin that extends another.
            assert!(!host.game_method_exact(BLOCK_CLASS, "hashCode", "()I"));
            keyed
        };
        for (mixins, kept) in [
            (&[("Child", BLOCK_CLASS), ("Parent", BEHAVIOUR)][..], true),
            (&[("Child", BLOCK_CLASS)][..], false),
            (
                &[("HashChild", BLOCK_CLASS), ("Parent", BEHAVIOUR)][..],
                false,
            ),
            (
                &[("ChildOfHash", BLOCK_CLASS), ("HashParent", ELSEWHERE)][..],
                false,
            ),
            (
                &[("ChildOfEquals", BLOCK_CLASS), ("EqualsParent", ELSEWHERE)][..],
                false,
            ),
        ] {
            // A cold launch builds the selection, a warm one reads it from the cache.
            let warm = Selection::from_bytes(&build(mixins).to_bytes()).unwrap();
            assert_eq!(answers(build(mixins)), kept, "{mixins:?}");
            assert_eq!(answers(warm), kept, "{mixins:?} from the cache");
        }

        // A plugin that may edit the class is not excused by an empty chain.
        let mut edited = build(&[("Child", BLOCK_CLASS), ("Parent", BEHAVIOUR)]);
        let configs = edited.plugin_configs(&[], &|_| None);
        edited.judge_plugins(&configs, &|_| None, &crate::runtime::PackScan::new([]));
        assert!(!answers(edited));
    }

    /// Any Mixin on the four family classes withholds the answers, even one that adds nothing.
    /// On the block classes only an `equals` or `hashCode` does, and on `Blocks` only what may
    /// change the block a constant holds.
    #[test]
    fn a_mixin_that_may_change_a_family_withholds_it() {
        const BEHAVIOUR: &str = "net/minecraft/world/level/block/state/BlockBehaviour";
        const PILLAR: &str = "net/minecraft/world/level/block/RotatedPillarBlock";
        const HASH: &str = "public int hashCode() { return 1; }";
        const EQUALS: &str = "public boolean equals(Object other) { return true; }";
        const OTHER: &str = "public int demo$other() { return 1; }";
        const BLOCKS: &str = "net/minecraft/world/level/block/Blocks";
        // The body is in `lambda$demo$listener$0`, a method `Blocks` does not have.
        const LISTENER: &str = "private static Runnable demo$listener() { return () -> {}; }";
        // The same body, run in place.
        const OWN_LAMBDA: &str =
            "private static void demo$own() { Runnable r = () -> {}; r.run(); }";
        const FACTORY: &str = "private static Object lambda$static$0(Object made) { return made; }";
        // Name, target, body, and whether STONE's and DEEPSLATE's families stay answered.
        let cases = [
            ("Families", FAMILIES, "", false, false),
            ("Family", FAMILY, "", false, false),
            ("Builder", BUILDER, "", false, false),
            ("Variant", VARIANT, "", false, false),
            ("BlockHash", BLOCK_CLASS, HASH, false, false),
            ("BlockEquals", BLOCK_CLASS, EQUALS, false, false),
            ("BehaviourHash", BEHAVIOUR, HASH, false, false),
            ("PillarEquals", PILLAR, EQUALS, true, false),
            ("BlockOther", BLOCK_CLASS, OTHER, true, true),
            ("BehaviourOther", BEHAVIOUR, OTHER, true, true),
            // It hands the lambda out, and nobody read who runs it.
            ("BlocksListener", BLOCKS, LISTENER, false, false),
            ("BlocksOwnLambda", BLOCKS, OWN_LAMBDA, true, true),
            ("BlocksFactory", BLOCKS, FACTORY, false, false),
        ];
        let sources: Vec<(String, String)> = cases
            .iter()
            .map(|(name, target, body, ..)| {
                let target = target.replace('/', ".");
                (
                    format!("demo/{name}.java"),
                    format!(
                        "package demo; import org.spongepowered.asm.mixin.*; \
                         @Mixin(targets = \"{target}\") public abstract class {name} {{ {body} }}"
                    ),
                )
            })
            .collect();
        let sources: Vec<(&str, &str)> = sources
            .iter()
            .map(|(path, body)| (path.as_str(), body.as_str()))
            .collect();
        let family = StdHost::new().block_family(&block("STONE")).unwrap();
        let host = |mixins: GameMixins| {
            let mut host = StdHost::new();
            host.install_game_mixins(mixins);
            host
        };
        if let Some(classes) = crate::runtime::mixin_handlers::testing::javac("block-families", &sources) {
            let classes: BTreeMap<String, crate::runtime::ClassFile> = classes
                .into_iter()
                .map(|(name, bytes)| (name, crate::runtime::ClassFile::parse(&bytes).unwrap()))
                .collect();
            for (name, target, _, stone, deepslate) in cases {
                let rows: BTreeMap<String, BTreeSet<String>> =
                    [(format!("demo/{name}"), [target.to_owned()].into())].into();
                let selection = Selection::build(&rows, vec![], &|class| classes.get(class));
                let host = host(GameMixins::Selected(selection.into()));
                let bases = [BLOCK_CLASS.to_owned(), BEHAVIOUR.to_owned()];
                assert_eq!(
                    host.keyed_by_identity(&bases),
                    !matches!(name, "BlockHash" | "BlockEquals" | "BehaviourHash"),
                    "{name}"
                );
                assert_eq!(answers_stone(&host), stone, "{name}");
                assert_eq!(
                    host.block_family(&block("DEEPSLATE")).is_some(),
                    deepslate,
                    "{name}"
                );
                // A member needs the family classes only.
                assert_eq!(
                    host.block_family_member(&family, "SLAB").is_some(),
                    !target.starts_with("net/minecraft/data/"),
                    "{name}"
                );
            }
        }

        // Only a selection known to be whole proves anything.
        assert!(answers_stone(&host(GameMixins::Absent)));
        assert!(!answers_stone(&host(GameMixins::Pending)));
        assert!(answers_stone(&host(GameMixins::Selected(
            Selection::default().into()
        ))));
        for target in [FAMILIES, FAMILY, BUILDER, VARIANT, BLOCK_CLASS, BEHAVIOUR] {
            let mut selection = Selection::default();
            selection.mark_incomplete(&[target.to_owned()].into());
            let host = host(GameMixins::Selected(selection.into()));
            assert!(!answers_stone(&host), "{target}");
        }
        let mut late = host(GameMixins::Selected(Selection::default().into()));
        late.note_late_selection();
        assert!(!late.keyed_by_identity(&[BLOCK_CLASS.to_owned()]));
        assert_eq!(
            late.family_lookup(&block("STONE")),
            Err("unverified family classes")
        );
        assert!(!answers_stone(&late));
    }
}

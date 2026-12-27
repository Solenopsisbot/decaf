//! Whether `DispenserBlock.DISPENSER_REGISTRY` still holds the behavior 26.3 registers for
//! `Items.BRUSH`, for a mod that reads that one entry (Better Archeology's `ModItems`).
//!
//! From javap of 26.3: `DispenserBlock.<clinit>` stores one `IdentityHashMap` in the static final
//! field. `DispenseItemBehavior.bootStrap`, which `Bootstrap.bootStrap` calls, passes `Items.BRUSH`
//! and a new `DispenseItemBehavior$11` to `registerBehavior` (bci 678..688), which puts it under
//! `item.asItem()`. No other game class names the map, and nothing takes an entry out.
//!
//! So the entry is there, and is the object the game made, once all of this holds
//! ([`StdHost::brush_behavior`]):
//!
//! - `Bootstrap.bootStrap` ran to its end ([`StdHost::bootstrap_completed`]);
//! - no Mixin that may apply, certain or not, changes one of those steps
//!   ([`StdHost::dispenser_registrations_kept`]);
//! - every class of the pack that can write the map by name ([`Names`]) is one that was read, by
//!   SHA-256 ([`READ`]), and none of those writes this entry.
//!
//! The last one does not ask what ran. An entrypoint that Decaf refused goes on in the game, so its
//! remaining code is judged like any other.
//!
//! The caller adds what the session saw. An answer says that there is such an object. It does not
//! say what the object does, nor that a mod's own registration reached the game.
//!
//! What the scan does not see is what [`crate::runtime::array_alias`] names: reflection that lists members,
//! names built at run time, `Unsafe`, JNI and generated classes.
use crate::runtime::hotspot_api::blocks::sha256::sha256;
use crate::runtime::{GameMixins, StdHost, Value};

/// The one object the game's map holds for the brush.
pub(crate) const BRUSH_BEHAVIOR: &str = "game/dispense-behavior/minecraft:brush";

/// The classes [`Names`] finds in the pinned pack, each read with javap: what it registers.
const READ: [[u8; 32]; 14] = [
    // biomesoplenty/init/ModVanillaCompat
    // Biomes O' Plenty 26.3.0.0.7: its own two buckets.
    [
        0x83, 0x81, 0xfc, 0xc1, 0xdc, 0xdc, 0x2a, 0x7a, 0x90, 0x34, 0x43, 0xa0, 0xee, 0x84, 0x5f,
        0x00, 0x05, 0x10, 0xd5, 0xb1, 0x6d, 0x12, 0x74, 0x27, 0x1f, 0xdc, 0x2d, 0xd8, 0x0f, 0xe9,
        0x2f, 0xeb,
    ],
    // com/crispytwig/naturalist/Naturalist
    // Naturalist 2.0.7: its own egg, buckets and caught animals.
    [
        0x56, 0x95, 0x0a, 0x48, 0x70, 0x83, 0xfc, 0x6e, 0x55, 0x38, 0xb7, 0x0c, 0x09, 0x6c, 0x85,
        0xc9, 0x78, 0xd3, 0x9f, 0xb3, 0x87, 0x31, 0x0c, 0x73, 0xb7, 0x0f, 0xd4, 0xfc, 0xe9, 0x76,
        0x0b, 0x99,
    ],
    // com/tiviacz/travelersbackpack/block/TravelersBackpackBlock
    // Traveler's Backpack 11.4.7: of the item registry, only its own `TravelersBackpackItem`s.
    [
        0x2b, 0x5b, 0x7f, 0xf7, 0x13, 0x80, 0x24, 0xa2, 0x7e, 0x1e, 0xe1, 0x7a, 0x15, 0x7a, 0x8d,
        0x1e, 0x7b, 0xa3, 0x17, 0x00, 0x11, 0x09, 0x12, 0x65, 0xc4, 0xf0, 0x26, 0x71, 0x19, 0x50,
        0x1c, 0xab,
    ],
    // de/ambertation/wover/block/impl/fluid/FluidRegistration
    // WorldWeaver 26.302.2, as the next four: the `BucketItem` it has just made and registered.
    [
        0x71, 0x30, 0x93, 0x94, 0x74, 0xc1, 0xae, 0x0a, 0x7b, 0x2b, 0x41, 0xf7, 0xd3, 0x00, 0xb0,
        0xb3, 0x2e, 0xaf, 0xa5, 0xf0, 0x5b, 0xb5, 0xa4, 0x06, 0x40, 0x6b, 0x50, 0x9e, 0x05, 0xda,
        0xd2, 0x99,
    ],
    // de/ambertation/wover/item/api/classify/ItemDefinition
    // `buildAndRegister` hands `ItemKind.created` the item it made, then registers it. The
    // registry throws for an item it already holds, so a factory that answered the brush would
    // end the launch there.
    [
        0xa8, 0x57, 0x1d, 0xe0, 0x54, 0xe6, 0xa0, 0x65, 0x4e, 0xa9, 0x36, 0x9b, 0x20, 0x69, 0x40,
        0x88, 0xeb, 0xa8, 0xc1, 0xab, 0x88, 0x3f, 0xe9, 0x4b, 0x29, 0x90, 0x06, 0xe8, 0x82, 0x44,
        0xef, 0x0d,
    ],
    // de/ambertation/wover/item/api/classify/ItemKind
    // Declares `created`, empty.
    [
        0xa8, 0x26, 0xd3, 0xb4, 0x6e, 0xde, 0xda, 0x2a, 0x7d, 0x7f, 0xc6, 0x42, 0x6e, 0x62, 0x6b,
        0x10, 0xed, 0x66, 0xe5, 0x6e, 0x71, 0x55, 0xfc, 0x8d, 0xb5, 0xcd, 0x0b, 0x37, 0xa3, 0xd7,
        0x25, 0xb4,
    ],
    // de/ambertation/wover/item/api/classify/Misc$6
    // `created`: a new `BallItem`.
    [
        0xc1, 0xa0, 0xbd, 0x65, 0x65, 0x9b, 0x0d, 0xa2, 0x1b, 0xeb, 0xac, 0x57, 0x7c, 0x88, 0xc1,
        0x28, 0xb5, 0xc2, 0x5f, 0xcc, 0x64, 0x42, 0xeb, 0xed, 0x4b, 0x14, 0x61, 0x94, 0x99, 0x09,
        0x4f, 0xa3,
    ],
    // de/ambertation/wover/item/api/classify/Misc$SpawnEggKind
    // `created`: a new `SpawnEggItem`, or a factory's item (`ItemDefinition` above).
    [
        0xd8, 0x3c, 0x90, 0x9d, 0xd6, 0xb5, 0xcf, 0x63, 0xbf, 0x34, 0x93, 0x3a, 0x3f, 0x6a, 0x22,
        0xd8, 0x59, 0x1f, 0xbc, 0x0a, 0x53, 0x03, 0xbb, 0xf1, 0x40, 0xfb, 0x68, 0xda, 0x79, 0x2e,
        0xf4, 0xfa,
    ],
    // fuzs/easyanvils/common/EasyAnvils
    // Easy Anvils 26.3.1: `Items.IRON_BLOCK`.
    [
        0x3d, 0x2c, 0xa0, 0x91, 0x4a, 0x36, 0x02, 0x56, 0xb5, 0x59, 0x73, 0xd9, 0x8f, 0x0a, 0xa0,
        0x4c, 0x8a, 0x92, 0x73, 0x4c, 0x2b, 0xec, 0xdb, 0x19, 0x44, 0xf7, 0xdb, 0x98, 0xe0, 0xce,
        0x3a, 0xb5,
    ],
    // fuzs/puzzleslib/common/api/client/init/v1/family/ClientBlockSetFamily
    // Puzzles Lib 26.3.19: another `registerFor`, for boat renderers.
    [
        0xa8, 0xfc, 0xf4, 0xdd, 0x9f, 0x02, 0x01, 0x38, 0x10, 0xa6, 0xb5, 0x41, 0x03, 0x07, 0x7c,
        0xac, 0xb6, 0xc0, 0x20, 0x67, 0x89, 0xc9, 0x01, 0x61, 0x4c, 0x06, 0x56, 0x57, 0x8f, 0xdc,
        0x84, 0xf3,
    ],
    // fuzs/puzzleslib/common/api/init/v3/family/BlockSetFamily
    // `registerFor(Map)`: a family's own boats. No class of the pack calls it ([`Names`] looks
    // for one).
    [
        0x57, 0xa4, 0x7c, 0x88, 0xf0, 0x45, 0x50, 0x14, 0x53, 0x93, 0xb0, 0x11, 0xbe, 0x77, 0x67,
        0xca, 0x5b, 0xbc, 0xc8, 0x0a, 0xdf, 0x6d, 0x14, 0xa0, 0xea, 0xd0, 0x65, 0x69, 0x1a, 0xea,
        0x73, 0x93,
    ],
    // net/Pandarix/item/ModItems
    // Better Archeology 1.3.9: `get(Items.BRUSH)`, then its own three brushes.
    [
        0x47, 0xbe, 0x21, 0xe4, 0x38, 0xbc, 0x39, 0xfa, 0x61, 0x78, 0xc3, 0xbd, 0x0e, 0xba, 0xc2,
        0x50, 0x0d, 0xc4, 0x31, 0x14, 0xd9, 0xe6, 0xf7, 0x66, 0x58, 0xae, 0xd9, 0x28, 0x0a, 0x1f,
        0xd3, 0x5f,
    ],
    // vectorwing/farmersdelight/common/CommonSetup
    // Farmer's Delight 3.6.30: its own rotten tomato.
    [
        0x6d, 0x6d, 0x0d, 0x69, 0x04, 0x47, 0xa4, 0x81, 0xde, 0x70, 0xd2, 0xf9, 0xe7, 0xa1, 0xf8,
        0x17, 0x86, 0x30, 0xd1, 0x35, 0x7c, 0x2e, 0x65, 0x2f, 0xb4, 0x5e, 0xac, 0x60, 0xd7, 0x59,
        0xf3, 0x58,
    ],
    // vectorwing/farmersdelight/common/block/entity/dispenser/CuttingBoardDispenseBehavior
    // `registerBehaviour` replaces the entry of any item it is given. No class of the pack calls
    // it ([`Names`] looks for one).
    [
        0xd1, 0x82, 0xb0, 0x24, 0xf3, 0x1a, 0x46, 0x25, 0xfc, 0xde, 0x6d, 0x13, 0x4a, 0x86, 0xc1,
        0x5f, 0xea, 0x29, 0x4a, 0x5c, 0xb2, 0x2e, 0xb8, 0x2c, 0x8a, 0x43, 0xc4, 0x59, 0x6e, 0x3f,
        0x56, 0xa1,
    ],
];

/// Feed what this module pins into the persistent selection cache key.
pub(crate) fn feed_cache_schema(sink: &mut dyn FnMut(&[u8])) {
    sink(b"dispenser-brush-v2");
    for digest in &READ {
        sink(digest);
    }
}

/// What the constant pool of one class names, for [`crate::runtime::PackScan`].
#[derive(Default)]
pub(crate) struct Names {
    /// The map, or one of the two methods that write it, under any owner.
    write: bool,
    dispenser: bool,
    brush: bool,
    /// `DispenseItemBehavior.bootStrap`: a second run stores new behaviors.
    behavior: bool,
    start: bool,
    /// The pack's own methods that register an item their caller chooses.
    cutting_board: bool,
    cutting_board_register: bool,
    family: bool,
    family_register: bool,
    created: bool,
    created_type: bool,
    /// WorldWeaver's item factories, whose item one of those methods registers.
    creator: bool,
}

impl Names {
    pub(crate) fn text(&mut self, text: &[u8]) {
        match text {
            b"DISPENSER_REGISTRY" | b"registerBehavior" | b"registerProjectileBehavior" => {
                self.write = true;
            }
            // A class reference, or the name `Class.forName` takes.
            b"net/minecraft/world/level/block/DispenserBlock"
            | b"net.minecraft.world.level.block.DispenserBlock" => self.dispenser = true,
            b"BRUSH" => self.brush = true,
            b"net/minecraft/core/dispenser/DispenseItemBehavior"
            | b"net.minecraft.core.dispenser.DispenseItemBehavior" => self.behavior = true,
            b"bootStrap" => self.start = true,
            b"vectorwing/farmersdelight/common/block/entity/dispenser/CuttingBoardDispenseBehavior" => {
                self.cutting_board = true;
            }
            b"registerBehaviour" => self.cutting_board_register = true,
            b"fuzs/puzzleslib/common/api/init/v3/family/BlockSetFamily"
            | b"fuzs/puzzleslib/common/api/init/v3/family/BlockSetFamily$Writable"
            | b"fuzs/puzzleslib/common/impl/init/BlockSetFamilyRegistrar" => self.family = true,
            b"registerFor" => self.family_register = true,
            b"created" => self.created = true,
            b"(Lnet/minecraft/world/item/Item;Lde/ambertation/wover/item/api/classify/ItemContext;)V" => {
                self.created_type = true;
            }
            // A class reference, or a lambda's type.
            _ => {
                self.creator |= text.ends_with(b"/classify/ItemCreator")
                    || text.ends_with(b"/classify/ItemCreator;");
            }
        }
    }

    /// Whether the class `bytes` with these names may write the brush's entry.
    pub(crate) fn may_write(&self, bytes: &[u8]) -> bool {
        self.may_write_beside(bytes, &READ)
    }

    fn may_write_beside(&self, bytes: &[u8], known: &[[u8; 32]]) -> bool {
        (self.write
            || self.brush && (self.dispenser || self.creator)
            || self.behavior && self.start
            || self.cutting_board && self.cutting_board_register
            || self.family && self.family_register
            || self.created && self.created_type)
            && !known.contains(&sha256(bytes))
    }
}

impl StdHost {
    /// The behavior `DISPENSER_REGISTRY` holds for `Items.BRUSH`. `None` says only that it is not
    /// known, never that there is none (module docs).
    pub fn brush_behavior(&self) -> Option<Value> {
        let GameMixins::Selected(selection) = self.game_mixins() else {
            return None;
        };
        (self.neoforge_game_classes != Some(true)
            && selection.brush_unwritten
            && self.bootstrap_completed()
            && self.dispenser_registrations_kept())
        .then(|| crate::runtime::game_object::server_value(BRUSH_BEHAVIOR.to_owned()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::PackScan;

    const DISPENSER: &str = "net/minecraft/world/level/block/DispenserBlock";

    /// A class whose constant pool holds `texts`, all the scan reads of one that names no array.
    fn class(texts: &[&str]) -> Vec<u8> {
        let mut class = vec![0xca, 0xfe, 0xba, 0xbe, 0, 0, 0, 69];
        class.extend(u16::try_from(texts.len() + 1).unwrap().to_be_bytes());
        for text in texts {
            class.push(1);
            class.extend(u16::try_from(text.len()).unwrap().to_be_bytes());
            class.extend(text.as_bytes());
        }
        class
    }

    fn pack(texts: &[&str]) -> PackScan {
        let mut scan = PackScan::new([]);
        scan.add("demo/Mod.class", &class(texts));
        scan
    }

    /// A launch in which one Mixin that cannot be read edits `target`.
    fn launched(side: &str, target: &str, scan: &PackScan) -> StdHost {
        let mut host = StdHost::new().with_environment_type(side);
        // Not certain on purpose: the rule holds whether or not the Mixin was applied.
        let row = format!("demo/Edit\t0\t{target}");
        host.set_launch_mixin_decisions(crate::runtime::LaunchMixinDecisions::parse(&[row]).unwrap());
        let rows = [("demo/Edit".to_owned(), [target.to_owned()].into())].into();
        let mut selection = crate::runtime::Selection::build(&rows, vec![], &|_| None);
        let _ = selection.prove_bootstrap(scan);
        host.install_game_mixins(GameMixins::Selected(selection.into()));
        host
    }

    /// Every way the pack has to write the entry, each beside a class that has only half of it.
    #[test]
    fn any_class_that_can_write_the_entry_and_was_not_read_ends_the_proof() {
        const BEHAVIOR: &str = "net/minecraft/core/dispenser/DispenseItemBehavior";
        const BOARD: &str =
            "vectorwing/farmersdelight/common/block/entity/dispenser/CuttingBoardDispenseBehavior";
        const FAMILY: &str = "fuzs/puzzleslib/common/api/init/v3/family/BlockSetFamily";
        const CREATED: &str = "(Lnet/minecraft/world/item/Item;Lde/ambertation/wover/item/api/classify/ItemContext;)V";
        const CREATOR: &str = "()Lde/ambertation/wover/item/api/classify/ItemCreator;";
        for texts in [
            &["DISPENSER_REGISTRY"][..],
            // Neither `BRUSH` nor the block: a loop over the registry, through a subclass.
            &["registerBehavior"],
            &["registerProjectileBehavior"],
            &[DISPENSER, "BRUSH"],
            &["BRUSH", "net.minecraft.world.level.block.DispenserBlock"],
            &[BEHAVIOR, "bootStrap"],
            &[BOARD, "registerBehaviour"],
            &[FAMILY, "registerFor"],
            &["created", CREATED],
            &["BRUSH", CREATOR],
        ] {
            let why = pack(texts).brush_unwritten().unwrap_err();
            assert!(why.contains("demo/Mod"), "{texts:?}: {why}");
        }
        for texts in [
            &[DISPENSER, "getDispenseMethod"][..],
            &["BRUSH"],
            &[BEHAVIOR, "dispense"],
            &["bootStrap"],
            &[BOARD, "INSTANCE"],
            &["registerBehaviour"],
            &[FAMILY, "getItem"],
            &["registerFor"],
            &["created"],
            &[CREATOR],
        ] {
            pack(texts).brush_unwritten().unwrap();
        }
        // Only the very file that was read is excused.
        let bytes = class(&["DISPENSER_REGISTRY"]);
        let mut names = Names::default();
        names.text(b"DISPENSER_REGISTRY");
        assert!(names.may_write(&bytes));
        assert!(!names.may_write_beside(&bytes, &[sha256(&bytes)]));
        assert!(names.may_write_beside(&class(&["DISPENSER_REGISTRY", "x"]), &[sha256(&bytes)]));

        // One worker's find survives the join. An unread or empty pack proves nothing.
        let mut whole = pack(&["demo"]);
        whole.merge(pack(&["DISPENSER_REGISTRY"]));
        assert!(whole.brush_unwritten().is_err());
        assert!(PackScan::new([]).brush_unwritten().is_err());
        let mut unread = pack(&["demo"]);
        unread.fail("a jar".into());
        assert!(unread.brush_unwritten().is_err());
    }

    #[test]
    fn the_brush_entry_needs_the_bootstrap_the_scan_and_unedited_steps() {
        const ELSEWHERE: &str = "net/minecraft/world/level/Level";
        let clean = pack(&["demo"]);
        let answer = launched("SERVER", ELSEWHERE, &clean).brush_behavior();
        let Some(Value::Host(behavior)) = &answer else {
            panic!("{answer:?}");
        };
        assert_eq!(behavior.key(), BRUSH_BEHAVIOR);
        // One object: every read answers it, and it outlives a server.
        let host = launched("SERVER", ELSEWHERE, &clean);
        assert_eq!(host.brush_behavior(), answer);
        assert_eq!(host.brush_behavior(), answer);
        assert!(host.is_strongly_reachable_handle(behavior));
        assert!(!crate::runtime::ends_with_the_server(behavior));
        assert_eq!(behavior.kind(), crate::runtime::HostKind::GameSingleton);
        assert_eq!(
            behavior.declared_types(),
            ["net/minecraft/core/dispenser/DispenseItemBehavior"]
        );
        for target in [
            DISPENSER,
            "net/minecraft/core/dispenser/DispenseItemBehavior",
            "net/minecraft/world/item/Items",
            "net/minecraft/world/item/Item",
            "net/minecraft/world/item/BrushItem",
            "net/minecraft/server/Bootstrap",
            "net/minecraft/server/Main",
        ] {
            let host = launched("SERVER", target, &clean);
            assert_eq!(host.brush_behavior(), None, "{target}");
        }
        for texts in [
            &["DISPENSER_REGISTRY"][..],
            &["registerBehavior"],
            &["net/minecraft/server/Bootstrap", "bootStrap"],
        ] {
            let host = launched("SERVER", ELSEWHERE, &pack(texts));
            assert_eq!(host.brush_behavior(), None, "{texts:?}");
        }
        // The client's bootstrap is proved by its first entrypoint. No selection proves nothing.
        let mut client = launched("CLIENT", ELSEWHERE, &clean);
        assert_eq!(client.brush_behavior(), None);
        client.begin_client_entrypoints();
        assert!(client.brush_behavior().is_some());
        assert_eq!(StdHost::new().brush_behavior(), None);
    }
}

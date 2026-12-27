//! Whether `BlockItemStateProperties.EMPTY` and `EMPTY.with(HONEY_LEVEL, 0)` are vanilla's here.
//!
//! In 26.3 (`javap -c -p` of `26.3.jar`) `EMPTY` is `new BlockItemStateProperties(Map.of())`, and
//! `with(property, value)` is
//! `new BlockItemStateProperties(Util.copyAndPut(properties, property.getName(), property.getName(value)))`.
//! `IntegerProperty.getName` is `Integer.toString`, and `BlockStateProperties.LEVEL_HONEY`, which
//! `BeehiveBlock.HONEY_LEVEL` copies, is `IntegerProperty.create("honey_level", 0, 5)`. So the one
//! answer is a new record that holds `{honey_level=0}`. decaf-hotspot's
//! `bridge/block_item_state.rs` asks here for both, and proves the 0 itself.
//!
//! The answer is yes only when the launch's Mixins on all of [`CLASSES`] are known, no config
//! plugin may edit one of them, and each Mixin is one of [`PINS`], by the SHA-256 of the class file
//! this launch gives real Mixin. What those do:
//!
//! * Axiom's `MixinBlockItemStateProperties` adds an interface, a `@Unique` tooltip cache that its
//!   constructor sets to null, a method of its own and a plain `RETURN` handler in `addToTooltip`.
//!   It leaves `<clinit>`, `with`, `equals` and the map as they are. The shim object does not
//!   implement that interface.
//! * ModernFix's `PropertyMixin` interns the name and compares it with `==` in `equals`. `getName`
//!   returns the same text.
//! * C2ME's `MixinUtil` replaces `Util.sequence` and its relatives, ModernFix's two `UtilMixin`s
//!   change `makeExecutor`'s thread factory and set the background executor, and Distant Horizons'
//!   has no member. None names `copyAndPut`, which reads only its arguments.
//!
//! Any other Mixin, or other bytes under one of these names, closes this.
use super::HostContext;
use crate::runtime::host_ref::BLOCK_ITEM_STATE;
use crate::runtime::{GameMixins, HostKind, HostRef, MethodRef, StdHost, Value};

const TOOLTIP_PROVIDER: &str = "net/minecraft/world/item/component/TooltipProvider";
const PROPERTY: &str = "net/minecraft/world/level/block/state/properties/Property";
const INTEGER_PROPERTY: &str = "net/minecraft/world/level/block/state/properties/IntegerProperty";
const UTIL: &str = "net/minecraft/util/Util";
/// The game classes whose code the two answers stand for, and the record's one interface.
const CLASSES: &[&str] = &[
    BLOCK_ITEM_STATE,
    TOOLTIP_PROVIDER,
    PROPERTY,
    INTEGER_PROPERTY,
    UTIL,
];

/// The Mixins that were read: target, name and digest.
type Pin = (&'static str, &'static str, [u8; 32]);
const PINS: &[Pin] = &[
    (
        BLOCK_ITEM_STATE,
        "com/moulberry/axiom/mixin/tooltip/MixinBlockItemStateProperties",
        [
            0x93, 0x79, 0x24, 0x22, 0xaa, 0xd0, 0x42, 0x41, 0x63, 0x8f, 0xa5, 0xe3, 0x74, 0x35,
            0xca, 0xa7, 0xb8, 0x90, 0x3f, 0x7b, 0x5e, 0x68, 0xe8, 0xc6, 0x49, 0xfc, 0x98, 0x5e,
            0x15, 0x31, 0x24, 0x26,
        ],
    ),
    (
        PROPERTY,
        "org/embeddedt/modernfix/common/mixin/perf/model_optimizations/PropertyMixin",
        [
            0x50, 0xe9, 0x85, 0xd4, 0x9e, 0xd7, 0x7a, 0x82, 0x98, 0xc3, 0xf5, 0x37, 0x2c, 0xa2,
            0x63, 0x25, 0x65, 0xe7, 0x59, 0x8f, 0xfd, 0x2f, 0x48, 0x67, 0x95, 0xa5, 0x56, 0x15,
            0xde, 0xb8, 0xef, 0x99,
        ],
    ),
    (
        UTIL,
        "com/ishland/c2me/opts/allocs/mixin/MixinUtil",
        [
            0x24, 0x48, 0x77, 0x41, 0x20, 0x1b, 0x0a, 0x35, 0x77, 0x5b, 0xba, 0x6f, 0xdc, 0xaa,
            0xe7, 0x2f, 0xb9, 0x1b, 0x68, 0xdb, 0x79, 0xca, 0x4d, 0x14, 0xfd, 0xbb, 0xc6, 0x9a,
            0x45, 0xa1, 0xd3, 0x96,
        ],
    ),
    (
        UTIL,
        "com/seibel/distanthorizons/fabric/mixins/server/MixinUtilBackgroundThread",
        [
            0x8d, 0x6e, 0x49, 0xc1, 0x24, 0x3f, 0xc7, 0x1d, 0xb1, 0xa0, 0xbb, 0x28, 0xb1, 0x9e,
            0x4e, 0x9e, 0xf8, 0x07, 0x7e, 0x4b, 0x34, 0xa6, 0x17, 0x80, 0x19, 0x9d, 0x1d, 0xbd,
            0x49, 0x52, 0xed, 0x7b,
        ],
    ),
    (
        UTIL,
        "org/embeddedt/modernfix/common/mixin/feature/cause_lag_by_disabling_threads/UtilMixin",
        [
            0x56, 0x70, 0x95, 0xdc, 0xbc, 0xd9, 0x7d, 0x16, 0x9d, 0xb7, 0x05, 0x9c, 0xe1, 0xe1,
            0x92, 0xc0, 0x86, 0xca, 0x5c, 0x11, 0xb8, 0xcb, 0xc5, 0x08, 0x42, 0xfb, 0xb2, 0x76,
            0x4c, 0x00, 0x22, 0x0b,
        ],
    ),
    (
        UTIL,
        "org/embeddedt/modernfix/common/mixin/perf/thread_priorities/UtilMixin",
        [
            0xbd, 0x1d, 0x6d, 0xeb, 0x78, 0xed, 0x53, 0xbc, 0xc5, 0x92, 0x53, 0xde, 0xe0, 0xfa,
            0xac, 0xfa, 0x68, 0x83, 0xed, 0xe6, 0x2f, 0xf3, 0x88, 0xe7, 0x02, 0xc3, 0xf7, 0xdb,
            0x7d, 0xba, 0x6f, 0x85,
        ],
    ),
];

/// Whether `r` is `BlockItemStateProperties.with(Property, Comparable)`.
pub fn block_item_state_with(r: &MethodRef) -> bool {
    r.owner == BLOCK_ITEM_STATE
        && r.name == "with"
        && r.descriptor
            == "(Lnet/minecraft/world/level/block/state/properties/Property;Ljava/lang/Comparable;)Lnet/minecraft/world/item/component/BlockItemStateProperties;"
}

fn empty_field(r: &MethodRef) -> bool {
    r.owner == BLOCK_ITEM_STATE
        && r.name == "EMPTY"
        && r.descriptor == "Lnet/minecraft/world/item/component/BlockItemStateProperties;"
}

/// Whether `receiver` is the object of `EMPTY` and `property` that of `LEVEL_HONEY`.
fn honey_operands(receiver: &Value, property: &Value) -> bool {
    matches!(receiver, Value::Host(h) if h.is_empty_block_item_state())
        && matches!(property, Value::Host(h)
            if h.kind() == HostKind::BlockStateProperty && h.canonical() && h.key() == "LEVEL_HONEY")
}

impl HostContext<'_, '_> {
    /// See the module docs. Asked for every answer: a selection that arrives or changes in between
    /// closes it.
    fn block_item_states_open(&self) -> bool {
        open(self.runtime.host, PINS, &|class| {
            self.runtime.proof_mixins_targeting(class).is_empty()
        })
    }

    /// The object of `BlockItemStateProperties.EMPTY`, when `field` is that field.
    pub fn empty_block_item_state(&self, field: &MethodRef) -> Option<Value> {
        (empty_field(field) && self.block_item_states_open())
            .then(|| Value::Host(HostRef::empty_block_item_state()))
    }

    /// The new record `EMPTY.with(HONEY_LEVEL, 0)` makes. The caller proves the 0.
    pub fn honey_block_item_state(
        &self,
        r: &MethodRef,
        receiver: &Value,
        property: &Value,
    ) -> Option<Value> {
        (block_item_state_with(r)
            && honey_operands(receiver, property)
            && self.block_item_states_open())
        .then(|| Value::Host(HostRef::honey_block_item_state()))
    }

    /// `left.equals(right)` where both hold what an answer here gave them, or `right` is null.
    pub fn block_item_states_equal(&self, left: &Value, right: &Value) -> Option<bool> {
        equal(left, right).filter(|_| self.block_item_states_open())
    }
}

/// A record's `equals`: the same class and equal maps.
fn equal(left: &Value, right: &Value) -> Option<bool> {
    let Value::Host(left) = left else {
        return None;
    };
    let left = left.block_item_states()?;
    match right {
        Value::Ref(None) => Some(false),
        Value::Host(right) => right.block_item_states().map(|right| left == right),
        _ => None,
    }
}

/// `unmixed` is the runtime's own index, which is all there is when no launch handed a selection
/// over.
fn open(host: &StdHost, pins: &[Pin], unmixed: &dyn Fn(&str) -> bool) -> bool {
    CLASSES.iter().all(|&class| {
        if host.linked_classes.contains_key(class) {
            return false;
        }
        // `None` while the selection is pending, incomplete for the class, or no longer the one read.
        let Some(edits) = host.possible_mixins(class) else {
            return false;
        };
        if !matches!(host.game_mixins(), GameMixins::Selected(_)) {
            return unmixed(class);
        }
        host.target_unedited(class)
            && edits.iter().all(|edit| {
                pins.iter().any(|(target, mixin, digest)| {
                    *target == class
                        && *mixin == edit.summary.mixin
                        && host.launch_mixin_is(mixin, digest)
                })
            })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::hotspot_api::blocks::sha256::sha256;
    use crate::runtime::mixin_handlers::testing::javac;
    use crate::runtime::{ClassFile, LaunchMixinDecisions, SelectedRow, Selection, Supplied};
    use std::collections::{BTreeMap, BTreeSet};

    type Files = BTreeMap<String, Vec<u8>>;

    const SOURCES: &[(&str, &str)] = &[
        (
            "net/minecraft/world/item/component/TooltipProvider.java",
            "package net.minecraft.world.item.component; public interface TooltipProvider {}",
        ),
        (
            "net/minecraft/world/item/component/BlockItemStateProperties.java",
            "package net.minecraft.world.item.component; public class BlockItemStateProperties {}",
        ),
        (
            "net/minecraft/world/level/block/state/properties/Property.java",
            "package net.minecraft.world.level.block.state.properties; public class Property {}",
        ),
        (
            "net/minecraft/world/level/block/state/properties/IntegerProperty.java",
            "package net.minecraft.world.level.block.state.properties; public class IntegerProperty {}",
        ),
        (
            "net/minecraft/util/Util.java",
            "package net.minecraft.util; public class Util {}",
        ),
        (
            "demo/Sources.java",
            r#"package demo;
            import org.spongepowered.asm.mixin.Mixin;
            @Mixin(net.minecraft.world.item.component.BlockItemStateProperties.class) class Known {}
            @Mixin(net.minecraft.world.item.component.BlockItemStateProperties.class) class Other {}
            @Mixin(net.minecraft.world.level.block.state.properties.Property.class) class KnownName {}
            @Mixin(net.minecraft.world.level.block.state.properties.Property.class) class OnProperty {}
            @Mixin(net.minecraft.world.item.component.TooltipProvider.class) interface OnTooltip {}
            @Mixin(net.minecraft.world.level.block.state.properties.IntegerProperty.class) class OnInteger {}
            @Mixin(net.minecraft.util.Util.class) class OnUtil {}"#,
        ),
    ];
    const KNOWN: (&str, &str) = ("demo/Known", BLOCK_ITEM_STATE);
    const KNOWN_NAME: (&str, &str) = ("demo/KnownName", PROPERTY);

    /// A launch that supplies `files` and applied each `(mixin, target)`.
    fn launch(files: &Files, selected: &[(&str, &str)]) -> StdHost {
        let mods: BTreeMap<String, ClassFile> = files
            .iter()
            .filter(|(name, _)| !name.starts_with("net/minecraft/"))
            .map(|(name, bytes)| (name.clone(), ClassFile::parse(bytes).unwrap()))
            .collect();
        let mut by_mixin = BTreeMap::<String, BTreeSet<String>>::new();
        for &(mixin, target) in selected {
            by_mixin
                .entry(mixin.into())
                .or_default()
                .insert(target.into());
        }
        let listed = by_mixin
            .iter()
            .map(|(mixin, targets)| SelectedRow {
                mod_id: "demo".into(),
                mixin: mixin.clone(),
                targets: targets.iter().cloned().collect(),
            })
            .collect();
        let rows: Vec<_> = selected
            .iter()
            .map(|(mixin, target)| format!("{mixin}\t1\t{target}"))
            .collect();
        let lookup = |name: &str| mods.get(name);
        let mut selection = Selection::build(&by_mixin, listed, &lookup);
        selection
            .resolve_graph_classes(&lookup, &|name| files.get(name).cloned().map(Supplied::Mod));
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        host.set_launch_mixin_decisions(LaunchMixinDecisions::parse(&rows).unwrap());
        host.install_game_mixins(GameMixins::Selected(selection.into()));
        host
    }

    #[test]
    fn only_the_listed_files_leave_the_gate_open() {
        let Some(files) = javac("block-item-state", SOURCES) else {
            return;
        };
        let pins = [
            (KNOWN.1, KNOWN.0, sha256(&files[KNOWN.0])),
            (KNOWN_NAME.1, KNOWN_NAME.0, sha256(&files[KNOWN_NAME.0])),
        ];
        // A launch's index names its Mixins, so nothing here may ask the runtime's.
        let asked = |_: &str| -> bool { panic!("a selection was handed over") };
        assert!(open(&launch(&files, &[]), &pins, &asked));
        assert!(open(&launch(&files, &[KNOWN, KNOWN_NAME]), &pins, &asked));
        for bad in [
            ("demo/Other", BLOCK_ITEM_STATE),
            ("demo/OnProperty", PROPERTY),
            ("demo/OnTooltip", TOOLTIP_PROVIDER),
            ("demo/OnInteger", INTEGER_PROPERTY),
            ("demo/OnUtil", UTIL),
        ] {
            assert!(!open(&launch(&files, &[bad]), &pins, &asked), "{bad:?}");
            assert!(
                !open(&launch(&files, &[KNOWN, bad]), &pins, &asked),
                "{bad:?} beside a known one"
            );
        }
        // The same name with other bytes, and the same file read for another target.
        for (target, digest) in [(KNOWN.1, [0; 32]), (PROPERTY, sha256(&files[KNOWN.0]))] {
            let pins = [(target, KNOWN.0, digest)];
            assert!(!open(&launch(&files, &[KNOWN]), &pins, &asked), "{target}");
        }
        // A selection that is not read yet.
        let mut pending = StdHost::new();
        pending.install_game_mixins(GameMixins::Pending);
        assert!(!open(&pending, &pins, &asked));
    }

    #[test]
    fn without_a_selection_the_runtimes_index_decides() {
        let host = StdHost::new();
        assert!(open(&host, PINS, &|_| true));
        for class in CLASSES {
            assert!(!open(&host, PINS, &|asked| asked != *class), "{class}");
        }
    }

    #[test]
    fn every_pin_names_a_class_that_is_checked() {
        for (target, mixin, _) in PINS {
            assert!(CLASSES.contains(target), "{mixin}");
        }
    }

    #[test]
    fn only_the_two_members_are_named() {
        let own = format!("L{BLOCK_ITEM_STATE};");
        let member = |owner: &str, name: &str, descriptor: &str| MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        };
        let with = format!("(L{PROPERTY};Ljava/lang/Comparable;){own}");
        assert!(empty_field(&member(BLOCK_ITEM_STATE, "EMPTY", &own)));
        assert!(block_item_state_with(&member(
            BLOCK_ITEM_STATE,
            "with",
            &with
        )));
        // The overload that copies the value out of a `BlockState`.
        let from_state =
            format!("(L{PROPERTY};Lnet/minecraft/world/level/block/state/BlockState;){own}");
        for r in [
            member(BLOCK_ITEM_STATE, "CODEC", &own),
            member(BLOCK_ITEM_STATE, "EMPTY", "Ljava/lang/Object;"),
            member("demo/States", "EMPTY", &own),
            member(BLOCK_ITEM_STATE, "with", &from_state),
            member("demo/States", "with", &with),
        ] {
            assert!(!empty_field(&r) && !block_item_state_with(&r), "{r:?}");
        }
    }

    #[test]
    fn with_takes_only_the_empty_object_and_the_honey_property() {
        let property = |key: &str| Value::Host(HostRef::new(HostKind::BlockStateProperty, key));
        let empty = Value::Host(HostRef::empty_block_item_state());
        let honey = property("LEVEL_HONEY");
        assert!(honey_operands(&empty, &honey));
        for receiver in [
            Value::Ref(None),
            Value::Host(HostRef::honey_block_item_state()),
            // The key without the read of the field that proves it.
            Value::Host(HostRef::new(HostKind::BlockItemState, "empty")),
            Value::Host(HostRef::new(
                HostKind::JarObject,
                format!("{BLOCK_ITEM_STATE}#01"),
            )),
        ] {
            assert!(!honey_operands(&receiver, &honey), "{receiver:?}");
        }
        for other in [
            Value::Ref(None),
            Value::Ref(Some("property/BlockStateProperties.LEVEL_HONEY".into())),
            property("AGE_3"),
            property("LEVEL"),
            // A property a mod made with the same name is another object.
            Value::Host(HostRef::new(HostKind::JvmProperty, "LEVEL_HONEY")),
        ] {
            assert!(!honey_operands(&empty, &other), "{other:?}");
        }
    }

    #[test]
    fn the_records_are_equal_by_content_and_never_one_object() {
        let handle = |value: &Value| match value {
            Value::Host(handle) => handle.clone(),
            _ => unreachable!(),
        };
        let same = |a: &Value, b: &Value| handle(a).same_object(&handle(b));
        let [empty, again] = [(); 2].map(|()| Value::Host(HostRef::empty_block_item_state()));
        let [first, second] = [(); 2].map(|()| Value::Host(HostRef::honey_block_item_state()));
        assert_eq!(same(&empty, &again), Some(true), "one static final object");
        assert_eq!(same(&first, &first.clone()), Some(true));
        assert_eq!(same(&first, &second), Some(false), "`with` makes a new one");
        assert_eq!(same(&empty, &first), Some(false));
        assert_eq!(handle(&empty).block_item_states(), Some(&[][..]));
        assert_eq!(
            handle(&first).block_item_states(),
            Some(&[("honey_level", "0")][..])
        );

        assert_eq!(equal(&empty, &again), Some(true));
        assert_eq!(equal(&first, &second), Some(true));
        assert_eq!(equal(&empty, &first), Some(false));
        assert_eq!(equal(&first, &Value::Ref(None)), Some(false));
        // What these hold is not known.
        let decoded = Value::Host(HostRef::decode(&handle(&first).encode()).unwrap());
        let own = Value::Host(HostRef::new(
            HostKind::JarObject,
            format!("{BLOCK_ITEM_STATE}#01"),
        ));
        for other in [decoded, own] {
            assert_eq!(handle(&other).block_item_states(), None);
            assert_eq!(equal(&first, &other), None);
            assert_eq!(equal(&other, &first), None);
        }
    }
}

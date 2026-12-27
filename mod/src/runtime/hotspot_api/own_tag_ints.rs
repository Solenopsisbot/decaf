//! Whether the `int`s a mod puts in its own `CompoundTag` reach `CustomData.of` unchanged here.
//!
//! In 26.3 (`javap -c -p` of `26.3.jar`) `CompoundTag.putInt` is
//! `tags.put(key, IntTag.valueOf(value))`, `CustomData.of` is `new CustomData(tag.copy())`,
//! `CompoundTag.copy` puts each entry's `copy()` in a new map, and `IntTag.copy` returns `this`.
//! decaf-hotspot's `bridge/own_tag_ints.rs` stands for exactly that, and asks here before it keeps
//! a number and again before it makes the data.
//!
//! The answer is yes only when the launch's Mixins on all four classes are known, `CustomData`,
//! `IntTag` and its cache have none, no config plugin may edit `CompoundTag`, and each Mixin on it
//! is one of [`PINS`], by the SHA-256 of the class file this launch gives real Mixin. What those
//! three do:
//!
//! * C2ME's `INbtCompound` is an empty interface.
//! * C2ME's `MixinNbtCompound` and Lithium's `CompoundTagMixin` give `new CompoundTag()` an empty
//!   fastutil map, and copy into a new one at once. Keys, values and independence are the same.
//!   Only iteration order differs, which no member `decaf.rt.CompoundTags` runs shows.
//!
//! None touches `putInt`. Any other Mixin, or other bytes under one of these names, closes this.
use super::HostContext;
use crate::runtime::recipe_models::{CUSTOM_DATA, OWN_CUSTOM_DATA};
use crate::runtime::{GameMixins, HostKind, HostRef, NbtCompound, StdHost, Value};

const COMPOUND_TAG: &str = "net/minecraft/nbt/CompoundTag";
/// The other classes whose code the two calls run.
const UNTOUCHED: &[&str] = &[
    CUSTOM_DATA,
    "net/minecraft/nbt/IntTag",
    "net/minecraft/nbt/IntTag$Cache",
];

/// The Mixins on `CompoundTag` that were read.
const PINS: &[(&str, [u8; 32])] = &[
    (
        "com/ishland/c2me/base/mixin/access/INbtCompound",
        [
            0xf5, 0x41, 0x7f, 0xc4, 0x3e, 0x6c, 0xf6, 0x3a, 0xb9, 0x12, 0xed, 0xc3, 0x94, 0x06,
            0xeb, 0x1e, 0x7d, 0xf4, 0xee, 0xaf, 0x01, 0xd2, 0x9c, 0x71, 0x50, 0x47, 0x38, 0x4c,
            0xe5, 0x5f, 0xfc, 0x5a,
        ],
    ),
    (
        "com/ishland/c2me/opts/allocs/mixin/MixinNbtCompound",
        [
            0x4b, 0x1d, 0xcd, 0xca, 0x9c, 0x67, 0x82, 0x0c, 0x31, 0x8a, 0xb2, 0x95, 0xcd, 0xe6,
            0xa7, 0x8d, 0xfc, 0xee, 0x2d, 0x7a, 0x7c, 0x1b, 0xec, 0x8a, 0x60, 0x32, 0x45, 0x88,
            0xda, 0x38, 0xaa, 0xa0,
        ],
    ),
    (
        "net/caffeinemc/mods/lithium/mixin/alloc/nbt/CompoundTagMixin",
        [
            0x83, 0x87, 0xf1, 0x46, 0xd1, 0x31, 0x52, 0x66, 0xfe, 0x8f, 0xcb, 0xf7, 0xac, 0xc3,
            0x2e, 0xba, 0x4a, 0xa9, 0x6d, 0xaa, 0x6a, 0x4a, 0x4c, 0xee, 0xda, 0x8f, 0x02, 0x27,
            0x88, 0xae, 0x87, 0x43,
        ],
    ),
];

impl HostContext<'_, '_> {
    /// See the module docs. Asked for every call: a selection that arrives or changes in between
    /// closes it for a number kept before.
    pub fn own_tag_ints_open(&self) -> bool {
        open(self.runtime.host, PINS, &|class| {
            self.runtime.proof_mixins_targeting(class).is_empty()
        })
    }
}

/// `unmixed` is the runtime's own index, which is all there is when no launch handed a selection
/// over.
fn open(host: &StdHost, pins: &[(&str, [u8; 32])], unmixed: &dyn Fn(&str) -> bool) -> bool {
    // `None` while the selection is pending, incomplete for the class, or no longer the one read.
    let Some(edits) = host.possible_mixins(COMPOUND_TAG) else {
        return false;
    };
    if !UNTOUCHED
        .iter()
        .all(|class| host.possible_mixins(class).is_some_and(<[_]>::is_empty))
    {
        return false;
    }
    if !matches!(host.game_mixins(), GameMixins::Selected(_)) {
        return unmixed(COMPOUND_TAG) && UNTOUCHED.iter().all(|class| unmixed(class));
    }
    host.target_unedited(COMPOUND_TAG)
        && edits.iter().all(|edit| {
            pins.iter().any(|(mixin, digest)| {
                *mixin == edit.summary.mixin && host.launch_mixin_is(mixin, digest)
            })
        })
}

impl StdHost {
    /// A new `CustomData` holding `data`, which the bridge read from a mod's own tag. `None` for
    /// an empty compound: the model has one object for every empty `CustomData`, 26.3 does not.
    pub fn new_own_custom_data(&mut self, data: NbtCompound) -> Option<Value> {
        (!data.is_empty()).then(|| self.recipes.alloc_own_custom_data(data))
    }

    /// What a `CustomData` this host made holds.
    pub fn custom_data_contents(&self, value: &Value) -> Option<&NbtCompound> {
        self.recipes.custom_data_of(value)
    }
}

/// Whether [`StdHost::new_own_custom_data`] made `handle`.
pub fn own_custom_data(handle: &HostRef) -> bool {
    handle.kind() == HostKind::CustomData
        && handle
            .key()
            .strip_prefix(OWN_CUSTOM_DATA)
            .is_some_and(|id| id.starts_with('/'))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::hotspot_api::blocks::sha256::sha256;
    use crate::runtime::mixin_handlers::testing::javac;
    use crate::runtime::{ClassFile, LaunchMixinDecisions, Nbt, SelectedRow, Selection, Supplied};
    use std::collections::{BTreeMap, BTreeSet};

    type Files = BTreeMap<String, Vec<u8>>;

    const SOURCES: &[(&str, &str)] = &[
        (
            "net/minecraft/nbt/CompoundTag.java",
            "package net.minecraft.nbt; public class CompoundTag {}",
        ),
        (
            "net/minecraft/nbt/IntTag.java",
            "package net.minecraft.nbt; public class IntTag { static class Cache {} }",
        ),
        (
            "net/minecraft/world/item/component/CustomData.java",
            "package net.minecraft.world.item.component; public class CustomData {}",
        ),
        (
            "demo/Sources.java",
            r#"package demo;
            import org.spongepowered.asm.mixin.Mixin;
            @Mixin(net.minecraft.nbt.CompoundTag.class) class Known {}
            @Mixin(net.minecraft.nbt.CompoundTag.class) class Other {}
            @Mixin(net.minecraft.nbt.IntTag.class) class OnInt {}
            @Mixin(targets = "net.minecraft.nbt.IntTag$Cache") class OnCache {}
            @Mixin(net.minecraft.world.item.component.CustomData.class) class OnData {}"#,
        ),
    ];
    const KNOWN: (&str, &str) = ("demo/Known", COMPOUND_TAG);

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

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    #[test]
    fn only_the_listed_files_on_the_tag_leave_the_gate_open() {
        let Some(files) = javac("own-tag-ints", SOURCES) else {
            return;
        };
        let pins = [(KNOWN.0, sha256(&files[KNOWN.0]))];
        // A launch's index names its Mixins, so nothing here may ask the runtime's.
        let asked = |_: &str| -> bool { panic!("a selection was handed over") };
        assert!(open(&launch(&files, &[]), &pins, &asked));
        assert!(open(&launch(&files, &[KNOWN]), &pins, &asked));
        for bad in [
            ("demo/Other", COMPOUND_TAG),
            ("demo/OnInt", UNTOUCHED[1]),
            ("demo/OnCache", UNTOUCHED[2]),
            ("demo/OnData", UNTOUCHED[0]),
        ] {
            assert!(!open(&launch(&files, &[bad]), &pins, &asked), "{bad:?}");
            assert!(
                !open(&launch(&files, &[KNOWN, bad]), &pins, &asked),
                "{bad:?} beside a known one"
            );
        }
        // The same name with other bytes.
        assert!(!open(
            &launch(&files, &[KNOWN]),
            &[(KNOWN.0, [0; 32])],
            &asked
        ));
        // A selection that is not read yet.
        let mut pending = StdHost::new();
        pending.install_game_mixins(GameMixins::Pending);
        assert!(!open(&pending, &pins, &asked));
    }

    #[test]
    fn without_a_selection_the_runtimes_index_decides() {
        let host = StdHost::new();
        assert!(open(&host, PINS, &|_| true));
        for class in UNTOUCHED.iter().chain([&COMPOUND_TAG]) {
            assert!(!open(&host, PINS, &|asked| asked != *class), "{class}");
        }
    }

    #[test]
    fn own_data_is_told_from_every_other() {
        let mut host = StdHost::new();
        let data = NbtCompound::from([("Age".into(), Nbt::Int(-24000))]);
        let own = host.new_own_custom_data(data.clone()).unwrap();
        let again = host.new_own_custom_data(data.clone()).unwrap();
        assert_ne!(own, again, "`of` makes a new object each time");
        assert_eq!(host.custom_data_contents(&own), Some(&data));
        let other = host.recipes.alloc_custom_data(data);
        let empty = crate::runtime::recipe_models::empty_custom_data();
        let is_own =
            |value: &Value| matches!(value, Value::Host(handle) if own_custom_data(handle));
        assert!(is_own(&own) && is_own(&again));
        assert!(!is_own(&other) && !is_own(&empty));
        assert_eq!(host.new_own_custom_data(NbtCompound::new()), None);
    }

    /// The Fabric 198 pack's own files. C2ME's are in jars inside its jar.
    #[test]
    #[ignore = "requires the Fabric 198 mod jars in DECAF_OWN_TAG_INTS_JARS"]
    fn the_packs_files_are_the_listed_ones() {
        use std::io::{Cursor, Read};
        fn read(jar: Vec<u8>, files: &mut Files) {
            let mut zip = zip::ZipArchive::new(Cursor::new(jar)).unwrap();
            for index in 0..zip.len() {
                let mut entry = zip.by_index(index).unwrap();
                let name = entry.name().unwrap().trim_end_matches(".class").to_owned();
                let nested = name.ends_with(".jar");
                if !nested && !PINS.iter().any(|(mixin, _)| *mixin == name) {
                    continue;
                }
                let mut bytes = Vec::new();
                entry.read_to_end(&mut bytes).unwrap();
                if nested {
                    read(bytes, files);
                } else {
                    files.insert(name, bytes);
                }
            }
        }
        let root = std::env::var_os("DECAF_OWN_TAG_INTS_JARS").unwrap();
        let mut files = Files::new();
        for entry in std::fs::read_dir(root).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_some_and(|e| e == "jar") {
                read(std::fs::read(path).unwrap(), &mut files);
            }
        }
        for (mixin, digest) in PINS {
            assert_eq!(hex(&sha256(&files[*mixin])), hex(digest), "{mixin}");
        }
        let selected: Vec<_> = PINS
            .iter()
            .map(|(mixin, _)| (*mixin, COMPOUND_TAG))
            .collect();
        let asked = |_: &str| -> bool { panic!("a selection was handed over") };
        assert!(open(&launch(&files, &selected), PINS, &asked));
        // One changed byte in any of them closes it.
        for (mixin, _) in PINS {
            let mut changed: Vec<_> = PINS.to_vec();
            for (name, digest) in &mut changed {
                if name == mixin {
                    digest[0] ^= 1;
                }
            }
            assert!(
                !open(&launch(&files, &selected), &changed, &asked),
                "{mixin}"
            );
        }
    }
}

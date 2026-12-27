//! ServerCore's `IMobCategory` on 26.3's `MobCategory`.
//!
//! `MobCategoryMixin` adds the interface and three `int` fields. Read with `javap -c -p` from
//! `servercore-fabric-1.5.21+26.3.jar`:
//!
//! * a hook at the constructor's `RETURN` stores its capacity argument in `originalCapacity` and
//!   `modifiedCapacity`, and 400 or 1 in `spawnInterval`. `servercore$getOriginalCapacity` returns
//!   the first, which nothing else writes. So it answers the literal the enum's initializer passes;
//! * `servercore$modifyCapacity(d)` stores `(int) (max * d)` in `modifiedCapacity`;
//! * `servercore$modifySpawningConfig(entry)` stores `entry.capacity()` in `max`, then
//!   `entry.despawnDistance()` in `despawnDistance`, then `entry.spawnInterval()`;
//! * a `HEAD` hook on `getMaxInstancesPerChunk` returns `modifiedCapacity` when it is not `max`.
//!
//! In a launch that surely applies that file, a cast of a constant to the interface succeeds and the
//! two setters return. [`StdHost::jvm_category_extended`] asks for it, and allows two other Mixins on
//! the enum. Carpet's reads `max` in a hook and a getter. Friends & Foes' appends constants. Neither
//! changes a constructor argument or writes a field of the ones there. Any Mixin not listed in
//! [`EXTENSION_PINS`], or a listed one that may not apply, proves nothing.
//!
//! The live world gets none of the stores, so each one is counted. `getMaxInstancesPerChunk` and
//! `getDespawnDistance` stay answered only while the stores leave the value 26.3 has
//! (`entity_registration::State::note_category_write`). `servercore$getSpawnInterval` is not
//! modelled: in the mod only a Mixin on `NaturalSpawner` calls it.
use crate::runtime::entity_builder::MOB_CATEGORY;
use crate::runtime::graph_mixins::digest;
use crate::runtime::helper_mixins::{Pin, pinned};
use crate::runtime::{GameMixins, MethodRef, StdHost};

const SERVERCORE: &str = "me/wesley1808/servercore/mixin/features/dynamic/MobCategoryMixin";
const EXTENSION: &str = "me/wesley1808/servercore/common/interfaces/IMobCategory";
const CARPET: &str = "carpet/mixins/MobCategory_spawnMixin";
const FRIENDS: &str = "com/faboslav/friendsandfoes/fabric/mixin/AddCustomSpawnGroupMixin";

/// The Mixins on `MobCategory` that were read whole.
pub(crate) const EXTENSION_PINS: &[Pin] = &[
    // `servercore-fabric-1.5.21+26.3.jar`
    Pin {
        target: MOB_CATEGORY,
        mixin: SERVERCORE,
        sha256: "72cd90f363e008879f513b879528f85c6b20e4eed8d3b94c6bda563ea9aa0344",
        declared: &[EXTENSION],
        used: &[(
            EXTENSION,
            "ec18e7c58f0d9c31598ba788a115ad6e6435b5658c9809ae595ae0412640e0c3",
        )],
        refmap: None,
        opened: None,
    },
    // `fabric-carpet-26.3+v260915.jar`
    Pin {
        target: MOB_CATEGORY,
        mixin: CARPET,
        sha256: "6d60877b88488f1c1aa48e7168f50ddec0ac682da69688d6085529622836c8ad",
        declared: &["carpet/fakes/SpawnGroupInterface"],
        used: &[],
        refmap: None,
        opened: None,
    },
    // `friendsandfoes-fabric-5.0.6+mc26.3.jar`
    Pin {
        target: MOB_CATEGORY,
        mixin: FRIENDS,
        sha256: "30eabca41eaa1e630fe00e20be63de2335aac304a955c10038c283a8bd43990f",
        declared: &[],
        used: &[],
        refmap: None,
        opened: None,
    },
];

/// One store ServerCore's two setters make.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CategoryWrite {
    /// `max`
    Capacity(i32),
    DespawnDistance(i32),
    SpawnInterval(i32),
    /// `modifiedCapacity`, from this factor of `max`
    Scale(f64),
}

impl CategoryWrite {
    fn undelivered(self) -> &'static str {
        match self {
            Self::Capacity(_) => "<capacity not delivered>",
            Self::DespawnDistance(_) => "<despawn distance not delivered>",
            Self::SpawnInterval(_) => "<spawn interval not delivered>",
            Self::Scale(_) => "<capacity factor not delivered>",
        }
    }
}

impl StdHost {
    /// Whether every constant of `MobCategory` has ServerCore's interface with the bodies in the
    /// module docs.
    fn category_extension_exact(&self) -> bool {
        let GameMixins::Selected(selection) = self.game_mixins() else {
            return false;
        };
        let (Some(edits), Some(classes)) = (
            self.entity_mixins(MOB_CATEGORY),
            selection.launch_classes.as_ref(),
        ) else {
            return false;
        };
        edits.iter().any(|edit| edit.summary.mixin == SERVERCORE)
            && edits.iter().all(|edit| {
                pinned(EXTENSION_PINS, selection, MOB_CATEGORY, &edit.summary).is_some_and(|pin| {
                    pin.used.iter().all(|&(name, sha256)| {
                        digest(sha256).is_some_and(|hash| classes.helpers.get(name) == Some(&hash))
                            && !self.entity_owner_hooked(name)
                            && self.pack_mixin_configs(name).is_empty()
                    })
                })
            })
    }

    /// Whether the constant `name` has the interface, with a capacity this host knows.
    pub fn jvm_category_extended(&self, name: &str) -> bool {
        self.entity_registration.original_capacity(name).is_some()
            && self.category_extension_exact()
    }

    /// `servercore$getOriginalCapacity` of the constant `name`.
    pub fn jvm_category_capacity(&mut self, name: &str) -> Option<i32> {
        if !self.jvm_category_extended(name) {
            return None;
        }
        self.note_missing_categories();
        self.entity_registration.original_capacity(name)
    }

    /// One store of ServerCore's setters on the constant `name`, counted as not delivered. `false`
    /// when it is not modelled, with nothing counted.
    pub fn jvm_category_write(&mut self, name: &str, write: CategoryWrite) -> bool {
        if !self.jvm_category_extended(name) {
            return false;
        }
        self.note_missing_categories();
        self.entity_registration.note_category_write(name, write);
        self.count_category(write.undelivered());
        true
    }

    /// The mod walks `MobCategory.values()` to reach the interface. Without the proof that adds
    /// Friends & Foes' constants (`StdHost::extend_categories`) that array lacks them, so the
    /// game would have made more of these calls. Counted once.
    fn note_missing_categories(&mut self) {
        let friends = self
            .entity_mixins(MOB_CATEGORY)
            .is_some_and(|edits| edits.iter().any(|edit| edit.summary.mixin == FRIENDS));
        if friends && self.entity_registration.first_missing_categories() {
            self.count_category("<added constants missing>");
        }
    }

    fn count_category(&mut self, what: &str) {
        let _ = self.unknown_host_call(&MethodRef {
            owner: "decaf/MobCategory".into(),
            name: what.into(),
            descriptor: "()V".into(),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::game_mixin_gate::Selection;
    use crate::runtime::helper_mixins::tests::{launch_with, pack_files, row};
    use crate::runtime::mixin_handlers::testing::javac;

    const SERVERCORE_EDIT: (&str, &str) = (SERVERCORE, MOB_CATEGORY);
    const CARPET_EDIT: (&str, &str) = (CARPET, MOB_CATEGORY);
    const FRIENDS_EDIT: (&str, &str) = (FRIENDS, MOB_CATEGORY);
    const PACK: [(&str, &str); 3] = [SERVERCORE_EDIT, CARPET_EDIT, FRIENDS_EDIT];

    #[test]
    fn the_category_extension_needs_servercores_certain_mixin_and_no_unread_one() {
        // Only names, shapes and digests decide. The real files are in the ignored test below.
        let Some(files) = javac(
            "category-extension",
            &[
                (
                    "net/minecraft/world/entity/MobCategory.java",
                    "package net.minecraft.world.entity; public class MobCategory {}",
                ),
                (
                    "me/wesley1808/servercore/common/interfaces/IMobCategory.java",
                    "package me.wesley1808.servercore.common.interfaces; public interface IMobCategory {}",
                ),
                (
                    "me/wesley1808/servercore/mixin/features/dynamic/MobCategoryMixin.java",
                    "package me.wesley1808.servercore.mixin.features.dynamic;\n\
                     @org.spongepowered.asm.mixin.Mixin(net.minecraft.world.entity.MobCategory.class)\n\
                     public class MobCategoryMixin implements me.wesley1808.servercore.common.interfaces.IMobCategory {}",
                ),
                (
                    "carpet/fakes/SpawnGroupInterface.java",
                    "package carpet.fakes; public interface SpawnGroupInterface {}",
                ),
                (
                    "carpet/mixins/MobCategory_spawnMixin.java",
                    "package carpet.mixins;\n\
                     @org.spongepowered.asm.mixin.Mixin(net.minecraft.world.entity.MobCategory.class)\n\
                     public class MobCategory_spawnMixin implements carpet.fakes.SpawnGroupInterface {}",
                ),
                (
                    "com/faboslav/friendsandfoes/fabric/mixin/AddCustomSpawnGroupMixin.java",
                    "package com.faboslav.friendsandfoes.fabric.mixin;\n\
                     @org.spongepowered.asm.mixin.Mixin(net.minecraft.world.entity.MobCategory.class)\n\
                     public class AddCustomSpawnGroupMixin {}",
                ),
                (
                    "demo/Quiet.java",
                    "package demo;\n\
                     @org.spongepowered.asm.mixin.Mixin(net.minecraft.world.entity.MobCategory.class)\n\
                     public class Quiet {}",
                ),
                (
                    "demo/OnExtension.java",
                    "package demo;\n\
                     @org.spongepowered.asm.mixin.Mixin(me.wesley1808.servercore.common.interfaces.IMobCategory.class)\n\
                     public interface OnExtension {}",
                ),
            ],
        ) else {
            return;
        };
        // `changed`: a file that is not the pinned one. The other pinned names get their digests.
        let host = |selected: &[(&str, &str)], rows: &[String], changed: Option<&str>| {
            launch_with(&files, selected, rows, |selection| {
                let classes = selection.launch_classes.as_mut().unwrap();
                // Production found the interface's file only for the Mixin that adds it.
                assert_eq!(
                    classes.helpers.contains_key(EXTENSION),
                    selected.contains(&SERVERCORE_EDIT)
                );
                let known = EXTENSION_PINS.iter().flat_map(|pin| {
                    std::iter::once((pin.mixin, pin.sha256)).chain(pin.used.iter().copied())
                });
                for (name, sha256) in known.filter(|(name, _)| changed != Some(*name)) {
                    let hash = digest(sha256).unwrap();
                    if let Some(found) = classes.mixins.get_mut(name) {
                        found.0 = hash;
                    }
                    if let Some(found) = classes.helpers.get_mut(name) {
                        *found = hash;
                    }
                }
                // The warm launch reads the same proof back.
                *selection = Selection::from_bytes(&selection.to_bytes()).unwrap();
            })
        };
        let exact = |selected: &[(&str, &str)], changed: Option<&str>| {
            let rows: Vec<_> = selected.iter().map(|&edit| row("1", edit)).collect();
            host(selected, &rows, changed).jvm_category_extended("MONSTER")
        };
        assert!(exact(&[SERVERCORE_EDIT], None));
        assert!(exact(&PACK, None));
        assert!(!exact(&[], None));
        assert!(!exact(&[CARPET_EDIT, FRIENDS_EDIT], None));
        for name in [SERVERCORE, CARPET, FRIENDS, EXTENSION] {
            assert!(!exact(&PACK, Some(name)), "{name}");
        }
        // A Mixin nobody read, even an empty one, and one on the interface.
        assert!(!exact(
            &[SERVERCORE_EDIT, ("demo/Quiet", MOB_CATEGORY)],
            None
        ));
        assert!(!exact(
            &[SERVERCORE_EDIT, ("demo/OnExtension", EXTENSION)],
            None
        ));
        // Each has to be certain.
        for (servercore, carpet) in [("0", "1"), ("1", "0")] {
            let rows = [row(servercore, SERVERCORE_EDIT), row(carpet, CARPET_EDIT)];
            let host = host(&[SERVERCORE_EDIT, CARPET_EDIT], &rows, None);
            assert!(!host.jvm_category_extended("MONSTER"));
        }
        // A target that may have more, and a Mixin the selection lacks.
        let sure = row("1", SERVERCORE_EDIT);
        for more in [format!("?\t{MOB_CATEGORY}"), row("1", CARPET_EDIT)] {
            let rows = [sure.clone(), more];
            let host = host(&[SERVERCORE_EDIT], &rows, None);
            assert!(!host.jvm_category_extended("MONSTER"), "{rows:?}");
        }

        // Every answered store is counted, and a refused one is not.
        let mut alone = host(&[SERVERCORE_EDIT], &[sure], None);
        assert_eq!(alone.jvm_category_capacity("MONSTER"), Some(70));
        assert_eq!(alone.jvm_category_capacity("MISC"), Some(-1));
        assert_eq!(alone.jvm_category_capacity("FRIENDSANDFOES_GLARES"), None);
        assert!(!alone.jvm_category_write("GLARES", CategoryWrite::Scale(1.0)));
        assert_eq!(alone.unknown_host_call_count(), 0);
        for write in [
            CategoryWrite::Capacity(70),
            CategoryWrite::DespawnDistance(128),
            CategoryWrite::SpawnInterval(1),
            CategoryWrite::Scale(1.0),
        ] {
            assert!(alone.jvm_category_write("MONSTER", write));
        }
        let mut counts = alone.unknown_host_calls();
        counts.sort();
        assert_eq!(
            counts,
            [
                "<capacity factor not delivered>",
                "<capacity not delivered>",
                "<despawn distance not delivered>",
                "<spawn interval not delivered>",
            ]
            .map(|name| (format!("decaf/MobCategory#{name}()V"), 1))
        );
        alone.note_late_selection();
        assert_eq!(alone.jvm_category_capacity("MONSTER"), None);
        assert!(!alone.jvm_category_write("MONSTER", CategoryWrite::Scale(1.0)));
        alone.install_game_mixins(GameMixins::Pending);
        assert!(!alone.jvm_category_extended("MONSTER"));

        // The enum lacks Friends & Foes' constants here, which is counted once.
        let mut pack = host(&PACK, &PACK.map(|edit| row("1", edit)), None);
        assert_eq!(pack.jvm_category_capacity("CREATURE"), Some(10));
        assert_eq!(pack.jvm_category_capacity("AMBIENT"), Some(15));
        assert_eq!(
            pack.unknown_host_calls(),
            [(
                "decaf/MobCategory#<added constants missing>()V".to_owned(),
                1
            )]
        );
        // Without a launch no class has the interface.
        assert!(!StdHost::new().jvm_category_extended("MONSTER"));
    }

    #[test]
    #[ignore = "requires the Fabric 198 mod jars in DECAF_FACTORY_HELPER_JARS"]
    fn the_packs_category_files_are_the_listed_ones() {
        let mut wanted = pack_files(EXTENSION_PINS);
        // Its interface is not pinned, but the proof has to find that it is a leaf.
        let leaf = Pin {
            target: MOB_CATEGORY,
            mixin: "carpet/fakes/SpawnGroupInterface",
            sha256: "be0464ec1b1947f68b4032a75f0ff5a422924d6a280c2cceda74cbfedb890ec8",
            declared: &[],
            used: &[],
            refmap: None,
            opened: None,
        };
        wanted.extend(pack_files(&[leaf]));
        let rows = PACK.map(|edit| row("1", edit));
        let host = launch_with(&wanted, &PACK, &rows, |_| {});
        assert!(host.jvm_category_extended("MONSTER"));
        for name in [SERVERCORE, CARPET, FRIENDS, EXTENSION] {
            let mut changed = wanted.clone();
            let bytes = changed.get_mut(name).unwrap();
            // Only the text of the SourceFile attribute differs.
            let at = bytes.windows(5).position(|w| w == b".java").unwrap();
            bytes[at + 1] = b'J';
            let host = launch_with(&changed, &PACK, &rows, |_| {});
            assert!(!host.jvm_category_extended("MONSTER"), "{name}");
        }
    }
}

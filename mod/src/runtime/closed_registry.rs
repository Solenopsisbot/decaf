//! What the game's block registry holds, when that is known whole.
//!
//! Between bootstrap and Fabric's delayed freeze `BuiltInRegistries.BLOCK` holds vanilla's blocks
//! and then every block a mod registered, in that order. The host has both: the vanilla ids in
//! order (`vanilla_block_order.rs`) and one row for each `Registry.register` it answered. So it can
//! answer a walk, and "no such id", if no write is missing from the rows.
//!
//! The rows say nothing about a write the host counted or never saw. The bridge knows of those and
//! asks only when there is none (`decaf-hotspot`'s `registry_views.rs`), as it does for the phase
//! and for the Mixins on the registry's own classes.
//!
//! Nor do they show what a mod's code registers when the game runs it where Decaf does not.
//! [`StdHost::block_registry_unseen`] names the first call where that may have happened:
//!
//! - a registration into any registry whose entry-added event escaped before it. Fabric runs the
//!   listeners inside it, and Decaf runs none.
//! - `RegistryEntryAddedCallback.allEntries`, which runs its listener on every present entry.
//! - a counted call that was handed code of a mod, unless its body in 26.3 is known only to store
//!   it ([`STORES`]). A type of the JDK shows that in the descriptor. For the others the bridge
//!   says when an operand was a lambda.
//!
//! What it does not see: a counted constructor or method that calls a method a mod's subclass
//! overrides, a skipped Mixin handler on some other class of the game, a flag of a stage that did
//! not run, and a class of the game that Decaf lacks, if one of these keeps a block from the rows.
//! So a launch answers no walk and no absence at all (`registry_views.rs`).
//!
//! This module checks the rest:
//!
//! - every row is one that 26.3's `MappedRegistry.register` accepts. It throws for an id or an
//!   object it already has, and for null. A row like that is of a call that failed or was handled
//!   by another mod's Mixin, and then nothing is known.
//! - `Blocks.<clinit>` registers what vanilla's does, in the same order and of the same classes.
//!   Every Mixin that may be on `Blocks` has to be one of [`BLOCKS_PINS`], whose files were read,
//!   and the classes that make the blocks no constant holds have to have none.
use crate::runtime::helper_mixins::{Pin, pinned};
use crate::runtime::{
    GameMixins, Host as _, MethodRef, RegistryEntry, StdHost, Value, host_ids, host_registry,
};
use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering};

const BLOCK: &str = "minecraft:block";
const BLOCKS: &str = "net/minecraft/world/level/block/Blocks";

/// Changes with every call that ends what [`StdHost::block_registry_unseen`] answers, in any host of
/// this process, so that a view held since can ask again.
static UNSEEN: AtomicU64 = AtomicU64::new(0);

/// The members that keep the code they are given for later. Read in 26.3, DataFixerUpper 10.0.21 and
/// Fabric API: each writes it to a field, or hands it to a constructor or lambda that does.
const STORES: &[(&str, &str)] = &[
    ("com/mojang/serialization/Codec", "flatXmap"),
    ("com/mojang/serialization/Codec", "xmap"),
    ("net/fabricmc/fabric/api/event/Event", "register"),
    (
        "net/minecraft/commands/synchronization/SingletonArgumentInfo",
        "contextFree",
    ),
    ("net/minecraft/network/codec/StreamCodec", "composite"),
    ("net/minecraft/world/entity/ai/sensing/SensorType", "<init>"),
    (
        "net/minecraft/world/entity/npc/villager/VillagerProfession",
        "<init>",
    ),
];

/// Whether a parameter of `r` is an interface of the JDK that carries code.
fn takes_code(r: &MethodRef) -> bool {
    let Some((parameters, _)) = r.descriptor.split_once(')') else {
        return false;
    };
    [
        "Ljava/util/function/",
        "Ljava/lang/Runnable;",
        "Ljava/util/concurrent/Callable;",
    ]
    .iter()
    .any(|ty| parameters.contains(ty))
        || r.owner == "net/fabricmc/fabric/api/event/registry/RegistryEntryAddedCallback"
            && r.name == "allEntries"
}

/// The Mixins on `Blocks` that register nothing and leave every block's place and class alone.
pub(crate) const BLOCKS_PINS: &[Pin] = &[
    // Debugify. Two `@ModifyArg` handlers that give a copied builder another `SoundType`.
    Pin {
        target: BLOCKS,
        mixin: "dev/isxander/debugify/mixins/basic/mc223153/BlocksMixin",
        sha256: "b153804a450f69ad1ea85f2cd4ccdea9f66665950d588f0fce5d34771f3ee828",
        declared: &[],
        used: &[],
        refmap: None,
        opened: None,
    },
    // Fabric registry sync. At the end of the initializer it adds a listener to the registry. For
    // each later block that calls `BlockState.initCache` on its states.
    Pin {
        target: BLOCKS,
        mixin: "net/fabricmc/fabric/mixin/registry/sync/BlocksMixin",
        sha256: "acd41f68ad1fef8656e00b328ca8e37b33dddbb67959cf01fba664cffd4e7249",
        declared: &[],
        used: &[],
        refmap: None,
        opened: None,
    },
];

/// The classes that `Blocks.<clinit>` leaves to name or make the blocks of a collection.
const BLOCK_MAKERS: [&str; 8] = [
    "net/minecraft/world/level/block/ColorCollection",
    "net/minecraft/world/level/block/WeatheringCopperCollection",
    "net/minecraft/world/level/block/WeatheringCopperCollection$ByState",
    "net/minecraft/world/level/block/WeatheringCopperCollection$1",
    "net/minecraft/world/level/block/ColorCollection$1",
    "net/minecraft/references/BlockItemIds",
    "net/minecraft/references/BlockIds",
    "net/minecraft/references/BlockItemId",
];

impl StdHost {
    /// The host counted `r`. `code` says that an operand is known to be code of a mod.
    pub fn note_unseen_registrar(&mut self, r: &MethodRef, code: bool) {
        if self.unseen_registrar.is_none()
            && (code || takes_code(r))
            && !STORES.contains(&(r.owner.as_str(), r.name.as_str()))
        {
            self.unseen_registrar = Some(format!("{}#{}{}", r.owner, r.name, r.descriptor));
            UNSEEN.fetch_add(1, Ordering::AcqRel);
        }
    }

    /// Changes with every such call, in any host of this process.
    pub fn unseen_registrars() -> u64 {
        UNSEEN.load(Ordering::Acquire)
    }

    /// The first call inside which the game may have run code of a mod that Decaf did not run
    /// there, so that a block may be registered that has no row. `None` when there is none.
    pub fn block_registry_unseen(&self) -> Option<String> {
        self.unseen_registrar
            .as_ref()
            .map(|call| format!("{call} may run a mod's code"))
            .or_else(|| {
                self.listened_registration().map(|row| {
                    format!(
                        "a mod's listener may run in the registration of {} in {}",
                        row.id, row.registry
                    )
                })
            })
    }

    /// Whether a write to `registry` that has no row surely left the block registry alone: the
    /// registry is another one, and no listener of a mod may have run in the write.
    pub fn write_spares_blocks(&self, registry: &Value) -> bool {
        Self::is_other_registry(registry)
            && !self.registry_add_hooks_exposed(
                host_registry::registry_id(registry).unwrap_or_default(),
            )
    }

    /// Whether `Blocks.<clinit>` makes and registers exactly vanilla's blocks in this launch.
    /// False without a settled selection.
    pub(crate) fn vanilla_blocks_kept(&self) -> bool {
        self.blocks_kept(BLOCKS_PINS)
    }

    fn blocks_kept(&self, pins: &'static [Pin]) -> bool {
        let kept =
            |owner: &str, listed: &dyn Fn(&crate::runtime::game_mixin_gate::SelectedMixin) -> bool| {
                !self.linked_classes.contains_key(owner)
                    && self
                        .possible_mixins(owner)
                        .is_some_and(|edits| edits.iter().all(|edit| listed(edit)))
            };
        !self.is_neoforge_game_classes()
            && kept(BLOCKS, &|edit| {
                matches!(self.game_mixins(), GameMixins::Selected(selection)
                    if pinned(pins, selection, BLOCKS, &edit.summary).is_some())
            })
            && BLOCK_MAKERS.iter().all(|owner| kept(owner, &|_| false))
    }

    /// The class the vanilla block `id` surely has in this launch, constant or not.
    pub fn vanilla_block_class(&self, id: &str) -> Option<&'static str> {
        crate::runtime::vanilla_blocks::block_class(id)
            .filter(|_| self.game_block_class_exact(id))
            .or_else(|| {
                crate::runtime::vanilla_block_order::class(id).filter(|_| self.vanilla_blocks_kept())
            })
    }

    /// The rows of the game's block registry `registry`, if the game accepted each. `made` says
    /// whether a mod's constructor made the object. A vanilla object is in the registry already, or
    /// in another one.
    fn accepted_rows(
        &self,
        registry: &Value,
        made: &dyn Fn(&Value) -> bool,
    ) -> Option<Vec<&RegistryEntry>> {
        if *registry != host_registry::registry(BLOCK)
            || self.jar_registries.contains(BLOCK)
            // Asks for a Fabric surface as well.
            || !self.vanilla_blocks_kept()
        {
            return None;
        }
        let rows: Vec<_> = self
            .registrations
            .iter()
            .filter(|row| row.registry == BLOCK)
            .collect();
        let mut ids = HashSet::new();
        let mut objects = HashSet::new();
        rows.iter()
            .all(|row| {
                // Two handles of the same made object have the same key.
                let Value::Host(object) = &row.value else {
                    return false;
                };
                made(&row.value)
                    && ids.insert(row.id.as_str())
                    && objects.insert(object.key())
                    && !crate::runtime::vanilla_blocks::is_vanilla_id(&row.id)
            })
            .then_some(rows)
    }

    /// Every block of `BuiltInRegistries.BLOCK` with its id, in `byId` order. `None` when the host
    /// cannot tell, and for any other registry.
    pub fn block_registry_walk(
        &self,
        registry: &Value,
        made: &dyn Fn(&Value) -> bool,
    ) -> Option<Vec<(String, Value)>> {
        let rows = self.accepted_rows(registry, made)?;
        Some(
            crate::runtime::vanilla_block_order::ids()
                .map(|id| {
                    let block = crate::runtime::game_object::server_value(format!("game/block/{id}"));
                    (id.to_owned(), block)
                })
                .chain(rows.iter().map(|row| (row.id.clone(), row.value.clone())))
                .collect(),
        )
    }

    /// Whether the game's block registry `registry` surely has no entry `id`, an `Identifier`.
    pub fn block_registry_lacks(
        &self,
        registry: &Value,
        id: &Value,
        made: &dyn Fn(&Value) -> bool,
    ) -> bool {
        host_ids::identifier_key(id).is_some_and(|id| {
            !crate::runtime::vanilla_blocks::is_vanilla_id(id)
                && self
                    .accepted_rows(registry, made)
                    .is_some_and(|rows| rows.iter().all(|row| row.id != id))
        })
    }

    /// How many rows the block registry has. A walk is over once this changes.
    pub fn block_registry_rows(&self) -> usize {
        self.registrations
            .iter()
            .filter(|row| row.registry == BLOCK)
            .count()
    }

    /// Whether a write to `registry` surely leaves the game's block registry alone: a registry a
    /// mod made, or another one of the game's.
    pub fn is_other_registry(registry: &Value) -> bool {
        match registry {
            Value::Host(handle) if handle.kind() == crate::runtime::HostKind::JarObject => true,
            _ => host_registry::registry_id(registry).is_some_and(|name| name != BLOCK),
        }
    }

    /// `ResourceKey.create` for an entry of the block registry, as `register` was given it.
    pub fn block_registry_key(id: &str) -> Value {
        host_ids::resource_key(
            &host_ids::registry_key_of(BLOCK),
            &host_ids::identifier_of_text(id),
            Some(id.to_owned()),
        )
    }

    /// `Optional.empty()`.
    pub fn absent_entry() -> Value {
        crate::runtime::host_optional::empty_optional()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::helper_mixins::tests::{hex, launch_with, pack_files, row};
    use crate::runtime::mixin_handlers::testing::javac;
    use crate::runtime::{HostKind, HostRef};

    const LISTED: (&str, &str) = ("demo/Listed", BLOCKS);
    const OTHER: (&str, &str) = ("demo/Other", BLOCKS);
    const MAKER: (&str, &str) = ("demo/Maker", BLOCK_MAKERS[0]);
    const ELSEWHERE: (&str, &str) = ("demo/Elsewhere", "net/minecraft/world/level/block/AirBlock");

    const SOURCES: &[(&str, &str)] = &[
        (
            "net/minecraft/world/level/block/Blocks.java",
            "package net.minecraft.world.level.block; public class Blocks {}",
        ),
        (
            "net/minecraft/world/level/block/ColorCollection.java",
            "package net.minecraft.world.level.block; public class ColorCollection {}",
        ),
        (
            "net/minecraft/world/level/block/AirBlock.java",
            "package net.minecraft.world.level.block; public class AirBlock {}",
        ),
        (
            "demo/Edits.java",
            "package demo;
            import net.minecraft.world.level.block.*;
            import org.spongepowered.asm.mixin.Mixin;
            @Mixin(Blocks.class) class Listed {}
            @Mixin(Blocks.class) class Other {}
            @Mixin(ColorCollection.class) class Maker {}
            @Mixin(AirBlock.class) class Elsewhere {}",
        ),
    ];

    fn blocks() -> Value {
        host_registry::registry(BLOCK)
    }

    fn object(class: &str, serial: u32) -> Value {
        Value::Host(HostRef::new(
            HostKind::JarObject,
            format!("{class}#0{serial}"),
        ))
    }

    fn made(value: &Value) -> bool {
        matches!(value, Value::Host(h) if h.kind() == HostKind::JarObject && h.key().contains("#0"))
    }

    fn host(rows: &[(&str, &str, Value)]) -> StdHost {
        let mut host = StdHost::with_counted_history();
        for (registry, id, value) in rows {
            host.registrations.push(RegistryEntry {
                registry: (*registry).to_owned(),
                id: (*id).to_owned(),
                value: value.clone(),
                declaration: None,
            });
        }
        host
    }

    fn lacks(host: &StdHost, id: &str) -> bool {
        host.block_registry_lacks(&blocks(), &host_ids::identifier_of_text(id), &made)
    }

    #[test]
    fn the_walk_is_vanillas_blocks_and_then_the_mods() {
        let (lamp, bench) = (object("demo/Lamp", 1), object("demo/Bench", 2));
        let host = host(&[
            (BLOCK, "demo:lamp", lamp.clone()),
            // Not of this registry, so neither is its id.
            ("minecraft:item", "demo:tool", object("demo/Tool", 3)),
            (BLOCK, "demo:a_bench", bench.clone()),
        ]);
        let walk = host.block_registry_walk(&blocks(), &made).unwrap();
        assert_eq!(walk.len(), 1288);
        assert_eq!(walk[1].0, "minecraft:stone");
        assert_eq!(
            walk[1].1,
            crate::runtime::game_object::server_value("game/block/minecraft:stone".into())
        );
        assert_eq!(walk[1286], ("demo:lamp".to_owned(), lamp));
        assert_eq!(walk[1287], ("demo:a_bench".to_owned(), bench));
        assert_eq!(host.block_registry_rows(), 2);

        assert!(lacks(&host, "demo:tool"));
        assert!(lacks(&host, "minecraft:not_a_block"));
        for present in ["demo:lamp", "minecraft:stone", "minecraft:white_wool"] {
            assert!(!lacks(&host, present), "{present}");
        }
        assert!(!host.block_registry_lacks(&blocks(), &Value::Ref(None), &made));
    }

    #[test]
    fn a_row_the_game_may_have_refused_closes_both_answers() {
        let lamp = object("demo/Lamp", 1);
        let first = (BLOCK, "demo:lamp", lamp.clone());
        let stone = crate::runtime::game_object::server_value("game/block/minecraft:stone".into());
        for (why, second) in [
            ("one id twice", (BLOCK, "demo:lamp", object("demo/Lamp", 2))),
            ("one object twice", (BLOCK, "demo:again", lamp)),
            (
                "a vanilla id",
                (BLOCK, "minecraft:stone", object("demo/Lamp", 2)),
            ),
            ("null", (BLOCK, "demo:null", Value::Ref(None))),
            ("a vanilla object", (BLOCK, "demo:stone", stone)),
        ] {
            let host = host(&[first.clone(), second]);
            assert!(
                host.block_registry_walk(&blocks(), &made).is_none(),
                "{why}"
            );
            assert!(!lacks(&host, "demo:other"), "{why}");
        }
        // Another registry, and NeoForge's own bootstrap.
        let items = host_registry::registry("minecraft:item");
        assert!(host(&[]).block_registry_walk(&items, &made).is_none());
        let neoforge = StdHost::new().with_neoforge_game_classes(true);
        assert!(neoforge.block_registry_walk(&blocks(), &made).is_none());
        assert!(!lacks(&neoforge, "demo:other"));
    }

    #[test]
    fn only_another_registry_is_surely_not_the_block_registry() {
        assert!(!StdHost::is_other_registry(&blocks()));
        assert!(!StdHost::is_other_registry(&Value::Ref(None)));
        assert!(!StdHost::is_other_registry(&Value::Ref(Some("x".into()))));
        assert!(StdHost::is_other_registry(&host_registry::registry(
            "minecraft:item"
        )));
        assert!(StdHost::is_other_registry(&object("demo/OwnRegistry", 4)));
    }

    #[test]
    fn only_listed_mixins_on_blocks_keep_its_registrations() {
        let Some(files) = javac("closed-registry", SOURCES) else {
            return;
        };
        let listed = |sha256: &str| -> &'static [Pin] {
            vec![Pin {
                target: BLOCKS,
                mixin: LISTED.0,
                sha256: sha256.to_owned().leak(),
                declared: &[],
                used: &[],
                refmap: None,
                opened: None,
            }]
            .leak()
        };
        let pins = listed(&hex(&files[LISTED.0]));
        let changed = listed(&hex(&files[OTHER.0]));
        for vote in ["1", "0"] {
            let cases: &[(&[(&str, &str)], bool)] = &[
                (&[], true),
                (&[LISTED], true),
                (&[ELSEWHERE], true),
                (&[OTHER], false),
                (&[LISTED, OTHER], false),
                (&[MAKER], false),
            ];
            for (selected, kept) in cases {
                let rows: Vec<_> = selected.iter().map(|&edit| row(vote, edit)).collect();
                let host = launch_with(&files, selected, &rows, |_| {});
                assert_eq!(host.blocks_kept(pins), *kept, "{selected:?}");
            }
        }
        let host = launch_with(&files, &[LISTED], &[row("1", LISTED)], |_| {});
        assert!(!host.blocks_kept(changed), "another file of that name");
        assert!(!host.vanilla_blocks_kept());
        assert_eq!(host.vanilla_block_class("minecraft:white_wool"), None);
        assert!(host.block_registry_walk(&blocks(), &made).is_none());
        let mut host = launch_with(&files, &[], &[], |_| {});
        assert_eq!(
            host.vanilla_block_class("minecraft:white_wool"),
            Some("net/minecraft/world/level/block/Block")
        );
        host.install_game_mixins(GameMixins::Pending);
        assert!(!host.vanilla_blocks_kept(), "not selected yet");
    }

    #[test]
    #[ignore = "requires the Fabric 198 mod jars in DECAF_FACTORY_HELPER_JARS"]
    fn the_packs_mixins_on_blocks_are_the_listed_files() {
        let files = pack_files(BLOCKS_PINS);
        let selected: Vec<_> = BLOCKS_PINS.iter().map(|p| (p.mixin, p.target)).collect();
        let rows: Vec<_> = selected.iter().map(|&edit| row("1", edit)).collect();
        assert!(launch_with(&files, &selected, &rows, |_| {}).vanilla_blocks_kept());
    }
}

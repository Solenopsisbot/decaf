//! The Mixins on `EntityType` that leave `EntityType$Builder.build` alone.
//!
//! Read with `javap` from `26.3.jar`. `build` calls one member of `EntityType`, its constructor.
//! That stores the sixteen arguments and an intrusive holder, and calls no other method of the
//! class. The static initializer calls none either.
//!
//! [`PINS`] lists the five Mixins the Fabric 198 pack has on the class, by the SHA-256 of their
//! files. None merges code into `<init>` or `<clinit>`, replaces a method, or adds a static
//! field. Each `@Inject` is on a method that `build` does not run. The product differs from
//! vanilla in its interfaces, which have no initializer, and in Fabric's two `Boolean` fields,
//! which its constructor leaves null.
//!
//! Not every subset is safe. Fabric's Mixin on the builder ends `build` by casting the product to
//! [`FABRIC_TYPE`], and throws an `IllegalStateException` when it is not one. So Fabric's Mixin on
//! `EntityType` has to be certain whenever the builder has a Mixin. Only Collective's, which has a
//! config plugin, may be uncertain.
//!
//! This proves nothing about the other classes `build` runs ([`EntityTypeEdit::unproven`]), and
//! nothing about a method of the product: `trackDeltas`, `onlyOpCanSetNbt`, `create`, `spawn` and
//! `by` do have hooks. The live gate checks the same files again through the class loader.
//!
//! The merge rules were read from sponge-mixin 0.17.5. The constructor was also compared with vanilla with and without Collective on JDK 25.
use crate::runtime::entity_builder::{ENTITY_BUILDER, ENTITY_TYPE, entity_companions};
use crate::runtime::graph_mixins::digest;
use crate::runtime::mixin_handlers::MixinSummary;
use crate::runtime::{GameMixins, MethodRef, Selection, StdHost};
use std::sync::Arc;

const BUILD: &str =
    "(Lnet/minecraft/resources/ResourceKey;)Lnet/minecraft/world/entity/EntityType;";
const FABRIC_TYPE: &str = "net/fabricmc/fabric/impl/object/builder/FabricEntityTypeImpl";

/// What the initializer runs or initializes beside the companions of `build`. No Mixin or class
/// tweak may reach these. `FeatureElement` has a default method, so its own initializer runs.
const INITIALIZED: &[&str] = &[
    "net/minecraft/world/flag/FeatureElement",
    "net/minecraft/world/level/entity/EntityTypeTest",
    "net/minecraft/network/codec/ByteBufCodecs",
    "net/minecraft/network/codec/ByteBufCodecs$32",
    "net/minecraft/network/codec/StreamCodec",
    "com/mojang/logging/LogUtils",
];

/// The initializer calls `Registry.byNameCodec`. This companion needs a separate proof.
#[cfg(test)]
const REGISTRY: &str = "net/minecraft/core/Registry";

/// An interface a Mixin adds, or a parent of one.
#[derive(Debug)]
struct Interface {
    name: &'static str,
    sha256: &'static str,
    parents: &'static [&'static str],
}

/// One Mixin the proof knows, by internal name.
#[derive(Debug)]
struct Pin {
    mixin: &'static str,
    sha256: &'static str,
    /// The interfaces it declares.
    declared: &'static [&'static str],
    /// Those and all their parents.
    interfaces: &'static [Interface],
    /// Its config's plugin, by binary name. Every hook only returns, and `getMixins` and
    /// `getRefMapperConfig` answer null, so only its vote matters.
    plugin: Option<(&'static str, &'static str)>,
}

const PINS: &[Pin] = &[
    // Naturalist 2.0.7. A hook at the head of `by(ValueInput)`.
    Pin {
        mixin: "com/crispytwig/naturalist/mixin/EntityTypeMixin",
        sha256: "813435aee3df6ccab329df4ffd8e2b0f01dc05bf515c24c7ac1acda68d6be927",
        declared: &[],
        interfaces: &[],
        plugin: None,
    },
    // Collective 8.88. A cancellable hook in the six-argument `spawn`.
    Pin {
        mixin: "com/natamus/collective/fabric/mixin/EntityTypeMixin",
        sha256: "d1da5813ec659e47ec879029803d0c05068a7523ac467a64649749106c7f2c44",
        declared: &[],
        interfaces: &[],
        plugin: Some((
            "com.natamus.collective.fabric.mixin.plugin.FabricMixinConfigPlugin",
            "bc96bfa6596079da4016b7f5182856c367c793a1a5e38dbc6b32fc9a4ee62b37",
        )),
    },
    // Architectury 22.1.7. Only adds an interface, with default methods.
    Pin {
        mixin: "dev/architectury/mixin/inject/MixinEntityType",
        sha256: "65f0e7646d7a1868806daf204da7bfb3fc3a95da2c36a697503dabb6378dbe63",
        declared: &["dev/architectury/extensions/injected/InjectedEntityTypeExtension"],
        interfaces: &[
            Interface {
                name: "dev/architectury/extensions/injected/InjectedEntityTypeExtension",
                sha256: "dbadf82979512dfa0d854e1b5af1213a70fd2bf7566480f77056cf129adfe5e0",
                parents: &["dev/architectury/extensions/injected/InjectedRegistryEntryExtension"],
            },
            Interface {
                name: "dev/architectury/extensions/injected/InjectedRegistryEntryExtension",
                sha256: "b57558a0f7b7a611c6283cf235d3f7be29ad3a94d41318047c57635383feb9e0",
                parents: &[],
            },
        ],
        plugin: None,
    },
    // Fabric API 0.168.0, lifecycle events. A hook where `create(Level, EntitySpawnRequest)`
    // returns.
    Pin {
        mixin: "net/fabricmc/fabric/mixin/event/lifecycle/EntityTypeMixin",
        sha256: "41b67431e8636dd3d480292a12236f5aea3aa662df2c06c9c2376e929e1b6b10",
        declared: &[],
        interfaces: &[],
        plugin: None,
    },
    // Fabric API 0.168.0, object builder. Two fields with setters, and cancellable hooks on
    // `trackDeltas` and `onlyOpCanSetNbt` that answer a field when it is not null.
    Pin {
        mixin: "net/fabricmc/fabric/mixin/object/builder/EntityTypeMixin",
        sha256: "1c6ceea22c4f2ddb81e21b659ada8497ddb2ddf51b655e8f8f65e618c863310b",
        declared: &[FABRIC_TYPE],
        interfaces: &[Interface {
            name: FABRIC_TYPE,
            sha256: "99605502e653e102c5767f421fae729ccc8c8ca446d0f41a8988486c689cde41",
            parents: &[],
        }],
        plugin: None,
    },
];

/// Evidence that the Mixins on `EntityType` do not change what `build` returns. A gate must also
/// check the live configs, [`Self::plugins`] and loader bytes, that no config maps names, and
/// that the other companions have their own evidence.
#[derive(Debug)]
pub struct EntityTypeEdit {
    generation: u64,
    selection: Arc<Selection>,
    /// Every Mixin that may be on the class.
    pins: Vec<&'static Pin>,
}

impl EntityTypeEdit {
    /// The Mixins, by internal name, with their SHA-256.
    pub fn mixins(&self) -> impl Iterator<Item = (&'static str, &'static str)> {
        self.pins.iter().map(|pin| (pin.mixin, pin.sha256))
    }

    /// Their config plugins, by binary name, with their SHA-256.
    pub fn plugins(&self) -> impl Iterator<Item = (&'static str, &'static str)> {
        self.pins.iter().filter_map(|pin| pin.plugin)
    }

    /// The mod classes the proof read, by internal name, with their SHA-256.
    pub fn used(&self) -> impl Iterator<Item = (&'static str, &'static str)> {
        self.pins
            .iter()
            .flat_map(|pin| pin.interfaces)
            .map(|interface| (interface.name, interface.sha256))
    }

    /// Classes that no Mixin or class tweak may reach.
    pub fn dependencies(&self) -> impl Iterator<Item = &'static str> {
        INITIALIZED
            .iter()
            .copied()
            .chain(self.used().map(|(class, _)| class))
    }

    /// The classes that still keep `r` from being answered: `EntityType` when this proof does not
    /// hold for the launch, and every other class with a Mixin that `build` or the initializer
    /// runs.
    pub fn unproven(&self, host: &StdHost, r: &MethodRef) -> Vec<&'static str> {
        let others = entity_companions(r)
            .iter()
            .copied()
            .filter(|&owner| owner != ENTITY_TYPE)
            .filter(|owner| host.entity_owner_hooked(owner));
        (!self.current(host, r))
            .then_some(ENTITY_TYPE)
            .into_iter()
            .chain(others)
            .collect()
    }

    /// Whether the launch still has the Mixins this was made from.
    pub(crate) fn current(&self, host: &StdHost, r: &MethodRef) -> bool {
        build_call(r)
            && self.generation == host.launch_mixin_generation()
            && matches!(host.game_mixins(), GameMixins::Selected(s)
                if Arc::ptr_eq(s, &self.selection))
            && host
                .possible_mixins(ENTITY_TYPE)
                .is_some_and(|edits| edits.len() == self.pins.len())
            && host.entity_mixins(ENTITY_BUILDER).is_some()
            && !self
                .dependencies()
                .any(|class| host.entity_owner_hooked(class))
    }
}

fn build_call(r: &MethodRef) -> bool {
    r.owner == ENTITY_BUILDER && r.name == "build" && r.descriptor == BUILD
}

/// The pin for the Mixin of `summary`, if the launch supplies exactly that file.
fn pinned(
    pins: &'static [Pin],
    selection: &Selection,
    summary: &MixinSummary,
) -> Option<&'static Pin> {
    let pin = pins.iter().find(|pin| pin.mixin == summary.mixin)?;
    let classes = selection.launch_classes.as_ref()?;
    let (sha256, edges) = classes.mixins.get(pin.mixin)?;
    let inert = pin.interfaces.iter().all(|interface| {
        classes.entity_source(interface.name)
            && classes.interfaces.get(interface.name).is_some_and(|facts| {
                !facts.default_initializer && facts.parents == interface.parents
            })
    });
    (digest(pin.sha256) == Some(*sha256)
        && classes.entity_source(pin.mixin)
        && !edges.is_interface
        && edges.soft.is_empty()
        && edges.declared == pin.declared
        && inert
        && summary.targets == [ENTITY_TYPE]
        && selection.plugin_edits_harmless(ENTITY_TYPE, pin.mixin)
        && selection
            .rows()
            .any(|row| row.mixin == pin.mixin && row.targets == [ENTITY_TYPE]))
    .then_some(pin)
}

impl StdHost {
    /// Clear `EntityType` for `build` when every Mixin that may be on it is one of [`PINS`].
    /// `None` for a class without a Mixin, which needs no proof. This does not see the files of
    /// the interfaces: use `HostContext::entity_type_edit`.
    pub(crate) fn entity_type_edit(&self, r: &MethodRef) -> Option<EntityTypeEdit> {
        self.entity_type_edit_from(PINS, r)
    }

    fn entity_type_edit_from(&self, pins: &'static [Pin], r: &MethodRef) -> Option<EntityTypeEdit> {
        let GameMixins::Selected(selection) = self.game_mixins() else {
            return None;
        };
        let edits = self.possible_mixins(ENTITY_TYPE)?;
        if edits.is_empty() {
            return None;
        }
        let rows = self.launch_mixin_decisions()?.mixins_targeting(ENTITY_TYPE);
        let certain = |mixin: &str| {
            let mut votes = rows.iter().filter(|(name, _)| name == mixin).peekable();
            votes.peek().is_some() && votes.all(|(_, certain)| *certain)
        };
        let pins = edits
            .iter()
            .map(|edit| {
                pinned(pins, selection, &edit.summary)
                    .filter(|pin| pin.plugin.is_some() || certain(pin.mixin))
            })
            .collect::<Option<Vec<_>>>()?;
        let castable = pins
            .iter()
            .any(|pin| pin.plugin.is_none() && pin.declared.contains(&FABRIC_TYPE));
        if !self.entity_mixins(ENTITY_BUILDER)?.is_empty() && !castable {
            return None;
        }
        let proof = EntityTypeEdit {
            generation: self.launch_mixin_generation(),
            selection: selection.clone(),
            pins,
        };
        proof.current(self, r).then_some(proof)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::entity_builder::{FactoryEdits, VEC3};
    use crate::runtime::mixin_handlers::testing::javac;
    use crate::runtime::{ClassFile, LaunchMixinDecisions, NativeError, SelectedRow, Supplied, Value};
    use std::collections::{BTreeMap, BTreeSet};

    type Files = BTreeMap<String, Vec<u8>>;

    const BUILDER_MIXIN: &str = "net/fabricmc/fabric/mixin/object/builder/EntityTypeBuilderMixin";
    const VOTED: (&str, &str) = ("demo/Voted", ENTITY_TYPE);
    const FABRIC: (&str, &str) = ("demo/Fabric", ENTITY_TYPE);
    const CHAINED: (&str, &str) = ("demo/Chained", ENTITY_TYPE);
    const ON_BUILDER: (&str, &str) = (BUILDER_MIXIN, ENTITY_BUILDER);

    const SOURCES: &[(&str, &str)] = &[
        (
            "net/minecraft/world/entity/EntityType.java",
            "package net.minecraft.world.entity; public class EntityType { public static class Builder {} }",
        ),
        (
            "net/minecraft/world/flag/FeatureElement.java",
            "package net.minecraft.world.flag; public interface FeatureElement {}",
        ),
        (
            "net/minecraft/core/Registry.java",
            "package net.minecraft.core; public interface Registry {}",
        ),
        (
            "net/minecraft/world/phys/Vec3.java",
            "package net.minecraft.world.phys; public class Vec3 {}",
        ),
        (
            "net/fabricmc/fabric/impl/object/builder/FabricEntityTypeImpl.java",
            "package net.fabricmc.fabric.impl.object.builder; public interface FabricEntityTypeImpl {}",
        ),
        (
            "net/fabricmc/fabric/mixin/object/builder/EntityTypeBuilderMixin.java",
            r#"package net.fabricmc.fabric.mixin.object.builder;
            @org.spongepowered.asm.mixin.Mixin(net.minecraft.world.entity.EntityType.Builder.class)
            public class EntityTypeBuilderMixin {}"#,
        ),
        (
            "demo/Sources.java",
            r#"package demo;
            import net.fabricmc.fabric.impl.object.builder.FabricEntityTypeImpl;
            import net.minecraft.core.Registry;
            import net.minecraft.world.entity.EntityType;
            import net.minecraft.world.flag.FeatureElement;
            import net.minecraft.world.phys.Vec3;
            import org.spongepowered.asm.mixin.Mixin;
            interface Base { default void base() {} }
            interface Middle extends Base { default void middle() {} }
            interface Busy { Object MADE = new Object(); default void busy() {} }
            @Mixin(EntityType.class) class Voted {}
            @Mixin(EntityType.class) class Fabric implements FabricEntityTypeImpl {}
            @Mixin(EntityType.class) class Chained implements Middle {}
            @Mixin(EntityType.class) class Orphan implements Middle {}
            @Mixin(EntityType.class) class Starting implements Busy {}
            @Mixin(EntityType.class) class Unknown {}
            @Mixin({EntityType.class, Vec3.class}) class Both {}
            @Mixin(FeatureElement.class) class Element {}
            @Mixin(Registry.class) class OnRegistry {}
            @Mixin(Vec3.class) class Vector {}
            @Mixin(Middle.class) class OnMiddle {}"#,
        ),
    ];

    fn build() -> MethodRef {
        MethodRef {
            owner: ENTITY_BUILDER.into(),
            name: "build".into(),
            descriptor: BUILD.into(),
        }
    }

    fn hex(bytes: &[u8]) -> String {
        crate::runtime::hotspot_api::blocks::sha256::sha256(bytes)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }

    /// Pins for the fixture's own Mixins. `demo/Orphan` leaves out the parent of its interface,
    /// and `demo/Starting` says nothing of an initializer.
    fn pins(files: &Files) -> &'static [Pin] {
        const NONE: &[&str] = &[];
        let listed: [(_, &'static [&'static str], &[(_, _)], bool); 6] = [
            ("demo/Voted", NONE, &[], true),
            ("demo/Fabric", &[FABRIC_TYPE], &[(FABRIC_TYPE, NONE)], false),
            (
                "demo/Chained",
                &["demo/Middle"],
                &[("demo/Middle", &["demo/Base"]), ("demo/Base", NONE)],
                false,
            ),
            (
                "demo/Orphan",
                &["demo/Middle"],
                &[("demo/Middle", NONE)],
                false,
            ),
            (
                "demo/Starting",
                &["demo/Busy"],
                &[("demo/Busy", NONE)],
                false,
            ),
            ("demo/Both", NONE, &[], false),
        ];
        let listed = listed.map(|(mixin, declared, interfaces, voted)| {
            let interfaces: Vec<_> = interfaces
                .iter()
                .map(|&(name, parents)| Interface {
                    name,
                    sha256: hex(&files[name]).leak(),
                    parents,
                })
                .collect();
            Pin {
                mixin,
                sha256: hex(&files[mixin]).leak(),
                declared,
                interfaces: interfaces.leak(),
                plugin: voted.then_some(("demo.Plugin", "")),
            }
        });
        Vec::from(listed).leak()
    }

    fn row(vote: &str, (mixin, target): (&str, &str)) -> String {
        match vote {
            "early" => format!("{mixin}\tearly\t{target}\t{target}"),
            _ => format!("{mixin}\t{vote}\t{target}"),
        }
    }

    /// A launch that supplies `files`, selects each `(mixin, target)`, and decided `rows`.
    fn launch(files: &Files, selected: &[(&str, &str)], rows: &[String]) -> StdHost {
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
        let lookup = |name: &str| mods.get(name);
        let mut selection = Selection::build(&by_mixin, listed, &lookup);
        selection
            .resolve_graph_classes(&lookup, &|name| files.get(name).cloned().map(Supplied::Mod));
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        host.set_launch_mixin_decisions(LaunchMixinDecisions::parse(rows).unwrap());
        host.install_game_mixins(GameMixins::Selected(selection.into()));
        host
    }

    fn certain(files: &Files, selected: &[(&str, &str)]) -> StdHost {
        let rows: Vec<_> = selected.iter().map(|&edit| row("1", edit)).collect();
        launch(files, selected, &rows)
    }

    #[test]
    fn listed_mixins_are_accepted_when_only_a_plugins_vote_is_open() {
        let Some(files) = javac("entity-type-votes", SOURCES) else {
            return;
        };
        let pins = pins(&files);
        for vote in ["1", "0", "early"] {
            let selected = [VOTED, FABRIC, CHAINED, ON_BUILDER];
            let mut rows: Vec<_> = selected.iter().map(|&edit| row("1", edit)).collect();
            rows[0] = row(vote, VOTED);
            let host = launch(&files, &selected, &rows);
            let proof = host.entity_type_edit_from(pins, &build()).unwrap();
            assert_eq!(proof.mixins().count(), 3);
            assert_eq!(proof.plugins().count(), 1);
            let dependencies: Vec<_> = proof.dependencies().collect();
            for class in [FABRIC_TYPE, "demo/Middle", "demo/Base", INITIALIZED[0]] {
                assert!(dependencies.contains(&class), "{class}");
            }
            assert!(proof.unproven(&host, &build()).is_empty());
        }
        // Without a Mixin on the builder nothing casts the product.
        let host = launch(&files, &[VOTED], &[row("0", VOTED)]);
        assert!(host.entity_type_edit_from(pins, &build()).is_some());
    }

    #[test]
    fn the_product_has_to_pass_the_builders_cast() {
        let Some(files) = javac("entity-type-cast", SOURCES) else {
            return;
        };
        let pins = pins(&files);
        let refused = |host: &StdHost| host.entity_type_edit_from(pins, &build()).is_none();
        assert!(refused(&certain(&files, &[VOTED, ON_BUILDER])));
        assert!(refused(&certain(&files, &[CHAINED, ON_BUILDER])));
        assert!(!refused(&certain(&files, &[FABRIC, ON_BUILDER])));
        for vote in ["0", "early"] {
            let selected = [FABRIC, ON_BUILDER];
            let rows = [row(vote, FABRIC), row("1", ON_BUILDER)];
            assert!(refused(&launch(&files, &selected, &rows)), "{vote}");
            // Whether the builder has its Mixin is not known.
            let rows = [row("1", FABRIC), row(vote, ON_BUILDER)];
            assert!(refused(&launch(&files, &selected, &rows)), "{vote}");
        }
    }

    #[test]
    fn anything_but_the_listed_files_is_refused() {
        let Some(files) = javac("entity-type-refusals", SOURCES) else {
            return;
        };
        let pins = pins(&files);
        let refused = |host: &StdHost| host.entity_type_edit_from(pins, &build()).is_none();
        assert!(!refused(&certain(&files, &[VOTED, CHAINED])));
        for mixin in ["demo/Unknown", "demo/Orphan", "demo/Starting"] {
            assert!(
                refused(&certain(&files, &[VOTED, (mixin, ENTITY_TYPE)])),
                "{mixin}"
            );
        }
        let both = launch(
            &files,
            &[("demo/Both", ENTITY_TYPE), ("demo/Both", VEC3)],
            &[format!("demo/Both\t1\t{ENTITY_TYPE},{VEC3}")],
        );
        assert!(refused(&both));
        // A class the initializer needs, and an interface one of the Mixins adds.
        for other in [
            ("demo/Element", "net/minecraft/world/flag/FeatureElement"),
            ("demo/OnMiddle", "demo/Middle"),
        ] {
            assert!(refused(&certain(&files, &[CHAINED, other])), "{other:?}");
        }
        // Another file under a listed name, and files the launch cannot supply.
        let mut changed = files.clone();
        let bytes = changed.get_mut("demo/Voted").unwrap();
        let at = bytes.windows(5).position(|w| w == b".java").unwrap();
        bytes[at + 1] = b'J';
        assert!(refused(&certain(&changed, &[VOTED])));
        for missing in ["demo/Chained", "demo/Middle", "demo/Base"] {
            let mut fewer = files.clone();
            fewer.remove(missing);
            assert!(refused(&certain(&fewer, &[CHAINED])), "{missing}");
        }
        // A target the launch cannot vouch for, and a Mixin only the launch names.
        for unknown in [
            format!("?\t{ENTITY_TYPE}"),
            "*\tglobal".into(),
            row("0", ("demo/Unknown", ENTITY_TYPE)),
        ] {
            let rows = [row("1", VOTED), unknown];
            assert!(refused(&launch(&files, &[VOTED], &rows)), "{rows:?}");
        }
        assert!(refused(&certain(&files, &[])));
        let host = certain(&files, &[VOTED]);
        for (name, descriptor) in [("build", "(Ljava/lang/String;)V"), ("noLootTable", BUILD)] {
            let r = MethodRef {
                name: name.into(),
                descriptor: descriptor.into(),
                ..build()
            };
            assert!(host.entity_type_edit_from(pins, &r).is_none(), "{name}");
        }
        let mut late = certain(&files, &[VOTED]);
        late.note_late_selection();
        assert!(refused(&late));
    }

    #[test]
    fn a_proof_covers_one_class_of_one_selection() {
        let Some(files) = javac("entity-type-scope", SOURCES) else {
            return;
        };
        let pins = pins(&files);
        let selected = [VOTED, ("demo/Vector", VEC3), ("demo/OnRegistry", REGISTRY)];
        let mut host = certain(&files, &selected);
        let proof = host.entity_type_edit_from(pins, &build()).unwrap();
        assert_eq!(proof.unproven(&host, &build()), [VEC3, REGISTRY]);
        let edits = FactoryEdits {
            entity_type: host.entity_type_edit_from(pins, &build()),
            ..Default::default()
        };
        assert!(host.entity_companion_unproven(&build(), Some(&edits)));
        let mut isolated = certain(&files, &[VOTED]);
        let proven = FactoryEdits {
            entity_type: isolated.entity_type_edit_from(pins, &build()),
            ..Default::default()
        };
        assert!(isolated.entity_companion_unproven(&build(), Some(&edits)));
        assert!(!isolated.entity_companion_unproven(&build(), Some(&proven)));
        isolated.note_late_selection();
        assert!(isolated.entity_companion_unproven(&build(), Some(&proven)));
        // The same Mixins selected again are another selection.
        let other = certain(&files, &selected);
        assert!(proof.unproven(&other, &build()).contains(&ENTITY_TYPE));
        host.note_late_selection();
        assert!(proof.unproven(&host, &build()).contains(&ENTITY_TYPE));
    }

    #[test]
    fn build_still_counts() {
        let Some(files) = javac("entity-type-gate", SOURCES) else {
            return;
        };
        let mut host = certain(&files, &[FABRIC]);
        assert!(host.entity_type_edit_from(pins(&files), &build()).is_some());
        let create = MethodRef {
            name: "createNothing".into(),
            descriptor: format!("(Lnet/minecraft/world/entity/MobCategory;)L{ENTITY_BUILDER};"),
            ..build()
        };
        let mut next = 0;
        let mut dispatch = |r: &MethodRef, receiver: Option<&Value>| {
            let edits = FactoryEdits::default();
            host.dispatch_audited_entity_builder(r, receiver, &[Value::Ref(None)], &mut next, edits)
                .unwrap()
        };
        let made = dispatch(&create, None).unwrap();
        assert!(matches!(
            dispatch(&build(), Some(&made)),
            Err(NativeError::UnknownHostCall(_))
        ));
    }

    #[test]
    fn every_pin_is_well_formed() {
        for (at, pin) in PINS.iter().enumerate() {
            let hashes = pin.interfaces.iter().map(|interface| interface.sha256);
            assert!(
                hashes
                    .chain([pin.sha256])
                    .chain(pin.plugin.map(|(_, sha256)| sha256))
                    .all(|hash| digest(hash).is_some())
            );
            assert!(PINS[..at].iter().all(|other| other.mixin != pin.mixin));
            // Every interface it reaches is pinned.
            let parents = pin.interfaces.iter().flat_map(|i| i.parents);
            assert!(
                pin.declared
                    .iter()
                    .chain(parents)
                    .all(|name| pin.interfaces.iter().any(|i| i.name == *name))
            );
        }
        let voted: Vec<_> = PINS.iter().filter(|pin| pin.plugin.is_some()).collect();
        assert_eq!(voted.len(), 1);
        assert!(voted[0].declared.is_empty());
    }

    /// The Fabric 198 pack's own files, with each vote Collective's plugin can leave.
    #[test]
    #[ignore = "requires the Fabric 198 mod jars in DECAF_FACTORY_HELPER_JARS"]
    fn the_packs_files_are_the_listed_ones() {
        use std::io::{Cursor, Read};
        fn read(jar: Vec<u8>, wanted: &BTreeMap<String, &str>, files: &mut Files) {
            let mut zip = zip::ZipArchive::new(Cursor::new(jar)).unwrap();
            for index in 0..zip.len() {
                let mut entry = zip.by_index(index).unwrap();
                let name = entry.name().unwrap().trim_end_matches(".class").to_owned();
                let nested = name.ends_with(".jar");
                if !nested && !wanted.contains_key(&name) {
                    continue;
                }
                let mut bytes = Vec::new();
                entry.read_to_end(&mut bytes).unwrap();
                if nested {
                    read(bytes, wanted, files);
                } else {
                    // Several mods bundle the same Fabric API module.
                    assert_eq!(hex(&bytes), wanted[&name], "{name}");
                    files.insert(name, bytes);
                }
            }
        }
        let mut wanted = BTreeMap::new();
        for pin in PINS {
            wanted.insert(pin.mixin.to_owned(), pin.sha256);
            for interface in pin.interfaces {
                wanted.insert(interface.name.to_owned(), interface.sha256);
            }
            if let Some((name, sha256)) = pin.plugin {
                wanted.insert(name.replace('.', "/"), sha256);
            }
        }
        let root = std::env::var_os("DECAF_FACTORY_HELPER_JARS").unwrap();
        let mut files = Files::new();
        for entry in std::fs::read_dir(root).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_some_and(|e| e == "jar") {
                read(std::fs::read(path).unwrap(), &wanted, &mut files);
            }
        }
        assert!(files.keys().eq(wanted.keys()));
        let selected: Vec<_> = PINS.iter().map(|pin| (pin.mixin, ENTITY_TYPE)).collect();
        for open in PINS {
            for vote in ["1", "0", "early"] {
                let rows: Vec<_> = selected
                    .iter()
                    .map(|&edit| row(if edit.0 == open.mixin { vote } else { "1" }, edit))
                    .collect();
                let proof = launch(&files, &selected, &rows).entity_type_edit(&build());
                assert_eq!(
                    proof.is_some(),
                    vote == "1" || open.plugin.is_some(),
                    "{} {vote}",
                    open.mixin
                );
            }
        }
    }
}

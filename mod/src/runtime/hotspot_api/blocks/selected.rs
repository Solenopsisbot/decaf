//! Which Mixins the block rules have to judge.
//!
//! Real Fabric weaves every selected Mixin, and a HotSpot launch none that targets a
//! game class, so a rule about such a class is a statement about each Mixin selected
//! for it. The one selection is the launch's own: what real Mixin chose once every
//! config plugin had answered ([`HostContext::mixin_selection`], docs/hotspot/mixin.md,
//! "Asking which mixins a class has"). The runtime's index alone would leave out a
//! Mixin whose plugin Decaf's interpreter can't run (w1220-p1b graphs review P1-1:
//! ferritecore's and modernfix's state-graph Mixins).
use super::*;
use crate::runtime::{
    GameMixins, Selection, Supplied,
    jar_classes::{InterfaceFacts, JarClass},
};
use std::collections::{BTreeMap, BTreeSet};

/// Proof-only facts from the launch loader. The selection cache rechecks all
/// their sources on a hit. Never installed into interpreter linkage.
#[derive(Debug, Default)]
pub(crate) struct LaunchClasses {
    pub(crate) mixins: BTreeMap<String, ([u8; 32], MixinInterfaces)>,
    pub(crate) interfaces: BTreeMap<String, InterfaceFacts>,
    pub(crate) ordinary: BTreeMap<String, ClassParents>,
    /// Lookups which cannot justify a type answer ([`unproved`] ones included).
    /// Distinguish these from unrelated classes outside the loader walk.
    pub(crate) unresolved: BTreeSet<String>,
    /// The mod classes the pinned Mixins of `registry_paths` and `description_id` run, by the hash
    /// of their file.
    pub(crate) helpers: BTreeMap<String, [u8; 32]>,
}

#[derive(Debug)]
pub(crate) struct ClassParents {
    pub(crate) super_name: String,
    pub(crate) interfaces: Vec<String>,
}

/// Whether `source` proves nothing about the type `name`: the original behind
/// a block shim, or a mod's own copy of the host's `MobCategory`. A stub can
/// declare anything, and the game's constants are never its objects.
fn unproved(name: &str, source: Option<&Supplied>) -> bool {
    match source {
        Some(Supplied::BlockShim(_)) => true,
        Some(Supplied::Mod(_)) => name == crate::runtime::entity_builder::MOB_CATEGORY,
        _ => false,
    }
}

/// A failed lookup must shadow any interpreter definition. Only names
/// outside the walk have no launch evidence at all.
pub(crate) enum LaunchType<'a> {
    Interface(&'a InterfaceFacts),
    Class(&'a ClassParents),
    Unresolved,
}

impl LaunchType<'_> {
    pub(crate) fn is_interface(&self) -> Option<bool> {
        match self {
            Self::Interface(_) => Some(true),
            Self::Class(_) => Some(false),
            Self::Unresolved => None,
        }
    }
}

impl LaunchClasses {
    pub(crate) fn definition(&self, name: &str) -> Option<LaunchType<'_>> {
        if self.unresolved.contains(name) {
            Some(LaunchType::Unresolved)
        } else if let Some(facts) = self.interfaces.get(name) {
            Some(LaunchType::Interface(facts))
        } else {
            self.ordinary.get(name).map(LaunchType::Class)
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct MixinInterfaces {
    pub(crate) is_interface: bool,
    pub(crate) accessor: bool,
    pub(crate) declared: Vec<String>,
    pub(crate) soft: Vec<String>,
}

impl MixinInterfaces {
    pub(crate) fn read(file: &ClassFile) -> Option<Self> {
        const ACC_INTERFACE: u16 = 0x0200;
        const ACC_SYNTHETIC: u16 = 0x1000;
        let is_interface = file.access_flags()? & ACC_INTERFACE != 0;
        // Sponge 0.17.5 MixinInfo.getVariant inspects ClassInfo.getMethods,
        // which excludes initializers. Even an empty interface qualifies.
        // ClassInfo.Method tests visible annotations, including on statics.
        let accessor = is_interface
            && file.methods.iter().all(|method| {
                method.name.starts_with('<')
                    || method.access & ACC_SYNTHETIC != 0
                    || method.annotations.iter().any(|a| {
                        matches!(
                            a.descriptor.as_str(),
                            crate::runtime::MIXIN_ACCESSOR_DESCRIPTOR | crate::runtime::MIXIN_INVOKER_DESCRIPTOR
                        )
                    })
            });
        Some(Self {
            is_interface,
            accessor,
            declared: file.interface_names(),
            soft: file
                .meta
                .soft_implements
                .interfaces()?
                .map(str::to_owned)
                .collect(),
        })
    }

    pub(crate) fn added(&self) -> impl Iterator<Item = &String> {
        self.declared.iter().chain(&self.soft)
    }
}

impl Selection {
    /// Resolve both confirmed and uncertain Mixins. Only the block rules
    /// require identical linked bytecode. Type proofs use the loader's
    /// declarations even when the interpreter holds a different release.
    pub fn resolve_graph_classes<'a>(
        &mut self,
        lookup: &dyn Fn(&str) -> Option<&'a ClassFile>,
        supplied: &dyn Fn(&str) -> Option<Supplied>,
    ) {
        let mut classes = LaunchClasses::default();
        let mixins = self.mixins();
        let roots: BTreeSet<_> = self.type_targets().chain(&mixins).collect();
        let mut walks = Vec::new();
        for name in roots {
            classes.unresolved.insert(name.clone());
            let source = supplied(name);
            let unproved = unproved(name, source.as_ref());
            let Some(Supplied::Mod(bytes) | Supplied::Parent(bytes) | Supplied::BlockShim(bytes)) =
                source
            else {
                continue;
            };
            // The summary and the selected Mixin must describe identical
            // bytes. A target, in contrast, need not be in the mod index.
            let file = if mixins.contains(name) {
                lookup(name).filter(|f| **f.raw == bytes).cloned()
            } else {
                ClassFile::parse(&bytes).ok()
            };
            let Some(file) = file.filter(|f| f.name == *name && f.meta.reparsable) else {
                continue;
            };
            let mut pending = Vec::new();
            if mixins.contains(name) {
                let Some(edges) = MixinInterfaces::read(&file) else {
                    continue;
                };
                pending.extend(edges.soft.iter().cloned());
                classes
                    .mixins
                    .insert(name.clone(), (sha256::sha256(&bytes), edges));
            }
            classes.record_declaration(name, file, unproved, &mut pending);
            walks.push(pending);
        }
        for pending in walks {
            classes.resolve_ancestors(pending, supplied);
        }
        classes.helpers = crate::runtime::registry_paths::helpers(&mixins, supplied);
        self.launch_classes = Some(classes);
    }

    /// Reflection can ask about a versioned class independently of a Mixin
    /// (including an interface removed by the selected Mixin definition).
    /// Extend the same proof graph without changing membership or replacing
    /// any unresolved answers from the Mixin walk.
    pub fn resolve_versioned_types(
        &mut self,
        names: &BTreeSet<String>,
        supplied: &dyn Fn(&str) -> Option<Supplied>,
    ) {
        if let Some(classes) = &mut self.launch_classes {
            for name in names {
                classes.resolve_ancestors(vec![name.clone()], supplied);
            }
        }
    }
}

impl LaunchClasses {
    /// Only for a hash-pinned Mixin in an entity construction proof or its pinned
    /// Fabric interface. The original must have been parsed and retained. An unknown
    /// source, mismatched pair or missing definition never populates these tables.
    /// A paired shim is still unresolved for queries about the running Java type.
    pub(crate) fn entity_source(&self, name: &str) -> bool {
        !self.unresolved.contains(name)
            || (name.starts_with("net/fabricmc/fabric/mixin/") && self.mixins.contains_key(name))
            || (matches!(
                name,
                "net/fabricmc/fabric/api/event/registry/FabricRegistry"
                    | "net/fabricmc/fabric/impl/object/builder/FabricEntityTypeImpl"
                    | "net/fabricmc/fabric/impl/registry/sync/ListenableRegistry"
                    | "net/fabricmc/fabric/impl/registry/sync/RemappableRegistry"
                    | "net/fabricmc/fabric/impl/tag/MappedRegistryExtension"
                    | "net/fabricmc/fabric/impl/tag/TagAliasEnabledRegistryLookup"
            ) && self.interfaces.contains_key(name))
    }

    /// Use the same loader for every edge. Knowing the name of a superclass
    /// does not establish which interfaces its selected definition implements.
    fn record_declaration(
        &mut self,
        name: &str,
        file: ClassFile,
        unproved: bool,
        pending: &mut Vec<String>,
    ) {
        // ACC_INTERFACE and Mixin's accessor subtype are independent.
        if file.access_flags().is_some_and(|flags| flags & 0x0200 == 0) {
            let interfaces = file.interface_names();
            pending.extend(interfaces.iter().cloned());
            let super_name = file.super_name.clone();
            if !super_name.is_empty() && super_name != "java/lang/Object" {
                pending.push(super_name.clone());
            }
            self.ordinary.insert(
                name.to_owned(),
                ClassParents {
                    super_name,
                    interfaces,
                },
            );
        } else if let Some(facts) = JarClass::parsed(file).interface_facts() {
            pending.extend(facts.parents.iter().cloned());
            self.interfaces.insert(name.to_owned(), facts);
        } else {
            return;
        }
        if !unproved {
            self.unresolved.remove(name);
        }
    }

    /// Bound each root independently and share completed lookups, including
    /// negative answers. The launcher's resolver records these for warm hits.
    fn resolve_ancestors(
        &mut self,
        mut pending: Vec<String>,
        supplied: &dyn Fn(&str) -> Option<Supplied>,
    ) {
        let mut remaining = crate::runtime::MAX_SUPERCLASS_WALK;
        while let Some(name) = pending.pop() {
            if self.definition(&name).is_some() {
                continue;
            }
            self.unresolved.insert(name.clone());
            if remaining == 0 {
                continue;
            }
            remaining -= 1;
            let source = supplied(&name);
            let unproved = unproved(&name, source.as_ref());
            let Some(Supplied::Mod(data) | Supplied::Parent(data) | Supplied::BlockShim(data)) =
                source
            else {
                continue;
            };
            if let Ok(file) = ClassFile::parse(&data)
                && file.name == name
                && file.meta.reparsable
            {
                self.record_declaration(&name, file, unproved, &mut pending);
            }
        }
    }
}

impl HostContext<'_, '_> {
    /// The Mixins a rule about `target` (internal name) has to judge, or `None` while
    /// they are not known or their new superinterfaces could run unproved
    /// initialization code, when the rule has to count.
    ///
    /// A Mixin whose plugin's decision is not certain is listed like the others: real
    /// Fabric may weave it, so it is judged as if it did. The rules only ever ask
    /// whether a Mixin changes vanilla's answer, and an answer that holds with the
    /// Mixin and without it is right either way.
    ///
    /// Without a launch ([`GameMixins::Absent`]: the interpreter, unit tests) nothing
    /// hands a selection over, and the runtime's own index stands.
    pub(super) fn judged_mixins(&self, target: &str) -> Option<Vec<String>> {
        let decided = self.mixin_selection(target);
        let selected = match (self.runtime.host.game_mixins(), decided) {
            (GameMixins::Pending, _) | (GameMixins::Selected(_), None) => None,
            (_, Some(rows)) if !rows.complete => None,
            (_, Some(rows)) => Some(rows.mixins.into_iter().map(|row| row.name).collect()),
            (GameMixins::Absent, None) => Some(self.runtime.proof_mixins_targeting(target)),
        }?;
        // Check before any graph equivalence shortcut. The pinned Mixin's
        // bytes do not pin the interfaces resolved by this launch.
        for name in &selected {
            let file = self.runtime.mixin_class(name)?;
            if let GameMixins::Selected(s) = self.runtime.host.game_mixins()
                && let Some(classes) = &s.launch_classes
                && classes.mixins.get(name)?.0 != sha256::class_sha256(file)
            {
                return None;
            }
            self.prove_interface_initialization(file)?;
        }
        Some(selected)
    }

    /// What [`equivalent`] says of `mixin` on the graph class `target`. Asked for every
    /// graph class of every block. The installed selection already holds the
    /// computed proofs. A second cache keyed only by the class and Mixin
    /// would reuse the old plugin verdict if the host replaces its selection.
    pub(super) fn graph_proofs(&self, target: &str, mixin: &str) -> GraphProofs {
        let host = &*self.runtime.host;
        GraphProofs {
            proven: equivalent::proven(host, target, mixin),
            plugin_harmless: equivalent::plugin_edits_harmless(host, target, mixin),
        }
    }
}

/// See [`HostContext::graph_proofs`].
#[derive(Debug, Clone, Copy)]
pub(crate) struct GraphProofs {
    /// [`equivalent::proven`]: the graph rule skips the Mixin.
    pub(super) proven: bool,
    /// [`equivalent::plugin_edits_harmless`]: if not, every answer the class gives counts.
    pub(super) plugin_harmless: bool,
}

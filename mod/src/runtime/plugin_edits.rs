//! Whether a Mixin config plugin edits a game class itself (w1220-p1b review, gate P2-2).
//!
//! Real Mixin hands the target's whole `ClassNode` to the config plugin twice for each Mixin it
//! applies, in `IMixinConfigPlugin.preApply` and `postApply`. A plugin can change any method
//! there, and no summary of the Mixin's own handlers shows it: modernfix rewrites
//! `BlockStateBase` in `postApply` of an otherwise ordinary Mixin, crawl adds a constant to the
//! `Pose` enum in `preApply`. So [`Selection::judge_plugins`] asks, for each selected Mixin and
//! each of its game targets, whether the hooks of its config's plugin can change that target, and
//! where they may, that Mixin counts as "may do anything" on that target: its copy in the
//! selection is opaque, and every gate that reads the target then counts.
//!
//! # The proof
//!
//! A hook leaves the target alone when nothing it runs can reach into the `ClassNode`. The node is
//! followed through the hook by [`flow`], the per-method dataflow of [`crate::runtime::array_alias`]. It may
//! only be compared, cast or tested; have one of [`READ_ONLY`]'s fields read; go to a pinned
//! reader ([`READERS`]); or be passed to a mod method that is judged the same way. Storing it,
//! returning it, capturing it in a lambda, calling a method on it, reading its `methods` or
//! `fields`, or passing it to code no mod jar holds fails the proof. So does a hook in an older
//! signature (Mixin calls those by reflection) and a class of the plugin's hierarchy that cannot be
//! read. The hook run is the first the superclasses declare, else those of every interface.
//!
//! * A static, special or private call names its method exactly.
//! * Any other call may run an override. Every class of the pack that declares a method of that
//!   name and descriptor is judged ([`PackScan::watch`]), whatever its type, and a lambda under
//!   that name fails the proof: the owner must be a class a mod jar holds, so a call through a
//!   JDK interface (`Consumer.accept`) fails it already.
//! * `if (mixinClassName.equals("..."))`, and the same on the target's name, is decided from the
//!   two names Mixin passes ([`fold_name_guards`]): most plugins edit one target only. Mixin
//!   passes both with dots (javap of sponge-mixin 0.17.5, `MixinInfo.preApply`).
//!
//! A Mixin belongs to every config whose `package` it is in; one in none (which no reading of the
//! jars explains) counts as edited. What this does not see is a change made outside the two hooks:
//! an `IExtension` or a replaced transformer a plugin installs by reflection in `onLoad`.
//!
//! # One edit that was read
//!
//! Crawl 0.15.0's `Plugin.preApply` adds the constant `CRAWLING` to `Pose` (javap): a field, its
//! construction ahead of the others in `<clinit>`, and a place at the end of `$values`. It leaves
//! every other constant's construction and store alone. Its `PoseMixin` stays opaque on `Pose`,
//! and [`SelectedMixin::appends_pose`] records the edit for the one rule that needs no more than
//! that (`facade_break_mode.rs`). The plugin is known by its SHA-256, never by its name.
use crate::runtime::array_alias::{PackScan, Site, flow};
use crate::runtime::game_mixin_gate::{SelectedMixin, Selection};
use crate::runtime::hotspot_api::blocks::sha256::sha256;
use crate::runtime::reference_identity::{instruction_length, successors};
use crate::runtime::{ClassFile, Cp, Method, MethodRef, MixinConfig};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

type Lookup<'a> = dyn Fn(&str) -> Option<&'a ClassFile> + 'a;

const CLASS_NODE: &str = "org/objectweb/asm/tree/ClassNode";
const CLASS_NODE_DESC: &str = "Lorg/objectweb/asm/tree/ClassNode;";
const CONFIG_PLUGIN: &str = "org/spongepowered/asm/mixin/extensibility/IMixinConfigPlugin";
/// Both hooks: `(targetClassName, targetClass, mixinClassName, mixinInfo)`.
const HOOK: &str = "(Ljava/lang/String;Lorg/objectweb/asm/tree/ClassNode;Ljava/lang/String;Lorg/spongepowered/asm/mixin/extensibility/IMixinInfo;)V";
const HOOKS: [&str; 2] = ["preApply", "postApply"];
/// The argument index of the `ClassNode`, and the local slots of the two names, in [`HOOK`].
const NODE: usize = 1;
const TARGET_SLOT: u16 = 1;
const MIXIN_SLOT: u16 = 3;

/// The `ClassNode` fields a hook may read: values that hold no part of the class's code or
/// members. `visibleAnnotations` is a list the hook could change, but only the class's own
/// run-time annotations, which no answer reads (conditional-mixin takes its `@Restriction` off
/// the target again there).
const READ_ONLY: &[&str] = &[
    "access",
    "name",
    "nestHostClass",
    "outerClass",
    "outerMethod",
    "outerMethodDesc",
    "signature",
    "sourceDebug",
    "sourceFile",
    "superName",
    "version",
    "visibleAnnotations",
];

/// Library methods that only read the node (javap of sponge-mixin 0.17.5): `getVisible` returns
/// the matching annotation of `visibleAnnotations`.
const READERS: &[(&str, &str, &str)] = &[(
    "org/spongepowered/asm/util/Annotations",
    "getVisible",
    "(Lorg/objectweb/asm/tree/ClassNode;Ljava/lang/Class;)Lorg/objectweb/asm/tree/AnnotationNode;",
)];

/// Crawl's enum edit (module docs): the target, the empty Mixin it is made under, and the plugin.
pub(crate) const POSE: &str = "net/minecraft/world/entity/Pose";
pub(crate) const CRAWL_POSE: &str = "ru/fewizz/crawl/mixin/PoseMixin";
const CRAWL_PLUGIN: [u8; 32] = [
    0x5b, 0x0d, 0x49, 0xc9, 0x7c, 0x67, 0xf7, 0xe8, 0x32, 0xb1, 0xb5, 0x67, 0x6f, 0x4b, 0xc0, 0xd2,
    0x3a, 0x8f, 0xfa, 0x71, 0xd8, 0x4d, 0xaf, 0x79, 0x9a, 0x97, 0x12, 0x5d, 0x4a, 0x9b, 0x98, 0xd8,
];

// Only the state at a known neighbour, during a placement. Cardinal Components
// tick callbacks and Fabric attachment accessors inherit code. Neither class
// in either chain defines, intercepts or calls getBlockState. The two C2ME
// handlers wrap getNextEntityId and random source construction. Their plugin
// adds ACC_VOLATILE to annotated fields only. All four remain opaque elsewhere.
const PLACEMENT_FILES: [(&str, [u8; 32]); 9] = [
    (
        "org/ladysnake/cca/mixin/level/common/MixinServerLevel",
        [
            0xc2, 0x5b, 0x4c, 0x6c, 0xa9, 0x66, 0x17, 0x81, 0x3f, 0x5f, 0xbb, 0x78, 0xba, 0x34,
            0xdf, 0x54, 0xc0, 0x9f, 0x7f, 0x72, 0xcc, 0xd5, 0x86, 0x60, 0x3e, 0xbf, 0xe3, 0x8b,
            0xe1, 0x38, 0x8b, 0x72,
        ],
    ),
    (
        "org/ladysnake/cca/mixin/level/common/MixinLevel",
        [
            0x38, 0xe1, 0x68, 0xd7, 0x7c, 0x1c, 0xd9, 0xc8, 0x35, 0x07, 0x7e, 0x55, 0x00, 0x33,
            0xb4, 0xef, 0x40, 0xd5, 0x2f, 0x8a, 0x31, 0xb8, 0x8f, 0x58, 0xf2, 0xec, 0x24, 0x6f,
            0xe1, 0xc2, 0x7f, 0xa4,
        ],
    ),
    (
        "net/fabricmc/fabric/mixin/attachment/LevelChunkMixin",
        [
            0x81, 0xa8, 0x04, 0x19, 0x88, 0x5b, 0xc0, 0x7d, 0x11, 0x75, 0x3f, 0x08, 0x61, 0xd1,
            0x61, 0xf2, 0xef, 0xdd, 0xf0, 0x63, 0x3c, 0x34, 0xa1, 0x86, 0xa0, 0xc9, 0x77, 0xe8,
            0x65, 0x7e, 0x96, 0x42,
        ],
    ),
    (
        "net/fabricmc/fabric/mixin/attachment/AttachmentTargetsMixin",
        [
            0xec, 0xc2, 0x88, 0x03, 0xbe, 0x2f, 0xf0, 0xee, 0x68, 0x52, 0x1b, 0x40, 0x8e, 0x0e,
            0x23, 0x84, 0xfe, 0x8d, 0xfc, 0xbd, 0x2a, 0x69, 0xd0, 0x09, 0x99, 0xaa, 0x4f, 0xb2,
            0x57, 0x5d, 0x29, 0xff,
        ],
    ),
    (
        "com/ishland/c2me/fixes/worldgen/threading_issues/mixin/threading/MixinServerWorld",
        [
            0x85, 0x81, 0x5b, 0x1d, 0xd4, 0x52, 0x11, 0xec, 0x09, 0xaa, 0xfd, 0xf8, 0xff, 0x3a,
            0xff, 0x9d, 0xc5, 0xee, 0x29, 0x92, 0x87, 0x10, 0xe6, 0xc8, 0x4a, 0x94, 0x5b, 0x49,
            0x10, 0xaa, 0x33, 0x6d,
        ],
    ),
    (
        "com/ishland/c2me/fixes/worldgen/threading_issues/mixin/threading_detections/random_instances/MixinWorld",
        [
            0x9a, 0x05, 0xce, 0x48, 0x5c, 0x1a, 0x8f, 0xcc, 0x21, 0x54, 0x5b, 0x78, 0x62, 0x88,
            0xdb, 0xa9, 0xe0, 0xf2, 0x3b, 0x42, 0x31, 0x2f, 0x67, 0xb2, 0x0b, 0x61, 0xcb, 0x31,
            0xe5, 0xf0, 0x56, 0x2f,
        ],
    ),
    (
        "com/ishland/c2me/fixes/worldgen/threading_issues/MixinPlugin",
        [
            0xda, 0xdc, 0x7f, 0xfd, 0x42, 0xde, 0xdd, 0xd8, 0x0a, 0x0f, 0x6d, 0x87, 0x48, 0x5f,
            0x86, 0x4c, 0xc1, 0x18, 0x73, 0xde, 0x34, 0x87, 0xdb, 0x0e, 0x68, 0xbc, 0xf6, 0x35,
            0xe1, 0x1e, 0x72, 0x17,
        ],
    ),
    (
        "com/ishland/c2me/fixes/worldgen/threading_issues/asm/ASMTransformerMakeVolatile",
        [
            0x75, 0x3c, 0xa4, 0x43, 0x0c, 0x8c, 0xa3, 0xf1, 0x6e, 0xa9, 0xfe, 0x8b, 0x3a, 0x58,
            0xfa, 0x64, 0x64, 0x62, 0x8a, 0x27, 0xff, 0xfc, 0x17, 0xa2, 0xd2, 0xd6, 0xf1, 0x8d,
            0x69, 0x68, 0xf0, 0xb8,
        ],
    ),
    (
        "com/ishland/c2me/base/common/ModuleMixinPlugin",
        [
            0xd4, 0xc8, 0xf3, 0x1d, 0x4f, 0xba, 0x90, 0xa5, 0x29, 0x62, 0xfb, 0x0e, 0x57, 0x0e,
            0x0e, 0xb5, 0x85, 0xee, 0xbd, 0x4c, 0xc6, 0xad, 0x1d, 0xa5, 0xd2, 0x91, 0x39, 0x43,
            0xd6, 0x87, 0xb5, 0x85,
        ],
    ),
];
/// C2ME 0.4.2-alpha.0.126's Mixin on `StructurePlaceSettings`, under the plugin of
/// `PLACEMENT_FILES[6..9]`. At each `RETURN` of the constructor it puts the new object's own
/// `processors` in a `Collections.synchronizedList`. It has no other handler, and no field of it
/// carries the annotation its plugin looks for.
pub(crate) const PLACE_SETTINGS_MIXIN: (&str, [u8; 32]) = (
    "com/ishland/c2me/fixes/worldgen/threading_issues/mixin/threading/MixinStructurePlacementData",
    [
        0x4d, 0x7b, 0xd7, 0xbc, 0x6e, 0x34, 0x98, 0x5a, 0x0e, 0x05, 0xef, 0xe3, 0x23, 0x59, 0x09,
        0x35, 0xa1, 0x41, 0x65, 0x18, 0xfa, 0x7a, 0xb9, 0x45, 0x74, 0x65, 0x54, 0xda, 0x41, 0x42,
        0x57, 0xff,
    ],
);
pub(crate) const PLACE_SETTINGS: &str =
    "net/minecraft/world/level/levelgen/structure/templatesystem/StructurePlaceSettings";
const SERVER_LEVEL: &str = "net/minecraft/server/level/ServerLevel";
const LEVEL: &str = "net/minecraft/world/level/Level";
const LEVEL_CHUNK: &str = "net/minecraft/world/level/chunk/LevelChunk";
const BEACON_CLASS: &str = "net/minecraft/world/level/block/entity/BeaconBlockEntity";

fn placement_read<'a>(
    target: &str,
    mixin: &str,
    configs: &PluginConfigs,
    lookup: &Lookup<'a>,
) -> bool {
    let Some(Some(plugins)) = configs.plugins.get(mixin) else {
        return false;
    };
    let pinned = |i: usize| {
        let (name, hash) = PLACEMENT_FILES[i];
        lookup(name).is_some_and(|f| f.name.as_str() == name && sha256(&f.raw) == hash)
    };
    if target == SERVER_LEVEL && mixin == PLACEMENT_FILES[0].0 {
        return plugins.is_empty() && pinned(0) && pinned(1);
    }
    if target == LEVEL_CHUNK && mixin == PLACEMENT_FILES[2].0 {
        return plugins.is_empty() && pinned(2) && pinned(3);
    }
    let i = match target {
        SERVER_LEVEL => 4,
        LEVEL => 5,
        _ => return false,
    };
    mixin == PLACEMENT_FILES[i].0
        && plugins.len() == 1
        && plugins.contains(PLACEMENT_FILES[6].0)
        && pinned(i)
        && (6..9).all(pinned)
}

/// Whether `mixin` on `target` is [`PLACE_SETTINGS_MIXIN`] under the one plugin that was read.
fn place_settings_read<'a>(
    target: &str,
    mixin: &str,
    configs: &PluginConfigs,
    lookup: &Lookup<'a>,
) -> bool {
    let pinned = |(name, hash): (&str, [u8; 32])| {
        lookup(name).is_some_and(|f| f.name.as_str() == name && sha256(&f.raw) == hash)
    };
    target == PLACE_SETTINGS
        && mixin == PLACE_SETTINGS_MIXIN.0
        && matches!(configs.plugins.get(mixin), Some(Some(plugins))
            if plugins.len() == 1 && plugins.contains(PLACEMENT_FILES[6].0))
        && pinned(PLACE_SETTINGS_MIXIN)
        && PLACEMENT_FILES[6..9].iter().all(|file| pinned(*file))
}

impl SelectedMixin {
    /// This row only, for getBlockState at a known position. Callers must
    /// still check the complete launch selection and every other row.
    pub fn keeps_placement_read(&self) -> bool {
        self.placement_read_kept
    }
}

/// The deepest call chain a hook is followed through.
const MAX_DEPTH: usize = 16;

/// Feed every policy constant of this module into the persistent selection cache key.
pub(crate) fn feed_cache_schema(sink: &mut dyn FnMut(&[u8])) {
    sink(b"plugin_edits-v6");
    for (name, digest) in PLACEMENT_FILES.into_iter().chain([PLACE_SETTINGS_MIXIN]) {
        sink(name.as_bytes());
        sink(&digest);
    }
    sink(&CRAWL_PLUGIN);
    sink(&(MAX_DEPTH as u64).to_be_bytes());
    for field in READ_ONLY {
        sink(field.as_bytes());
    }
    for &(owner, name, desc) in READERS {
        sink(owner.as_bytes());
        sink(name.as_bytes());
        sink(desc.as_bytes());
    }
}

/// The plugins of the selected Mixins' configs, from [`Selection::plugin_configs`].
#[derive(Debug, Default)]
pub struct PluginConfigs {
    /// Mixin → the plugins (internal names) of the configs whose package it is in; `None` when it
    /// is in no known config.
    plugins: BTreeMap<String, Option<BTreeSet<String>>>,
    /// Mixin → whether any matching config declares a `refmap` or `parent` (which can rename
    /// accessed fields or attach a plugin/refmap).
    remaps_or_parents: BTreeMap<String, bool>,
    /// The methods an overridable call hands the node to: every one the pack declares must be
    /// known before the plugins can be judged.
    watched: BTreeSet<(String, String)>,
}

impl PluginConfigs {
    /// The `(name, descriptor)` pairs [`PackScan::watch`] must collect. Empty in most packs.
    pub fn watched(&self) -> impl Iterator<Item = (String, String)> + '_ {
        self.watched.iter().cloned()
    }
}

/// One plugin that may change a selected Mixin's target, for the launch's log.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct PluginEdit {
    /// The plugin's internal name, or `None` when the Mixin is in no known config.
    pub plugin: Option<String>,
    pub mixin: String,
    pub target: String,
    pub why: String,
}

impl Selection {
    /// Find each selected Mixin's config plugins, and which methods of the pack their hooks may
    /// hand a target to. `configs` are every loaded jar's.
    pub fn plugin_configs<'a>(
        &self,
        configs: &[MixinConfig],
        lookup: &Lookup<'a>,
    ) -> PluginConfigs {
        let mut out = PluginConfigs::default();
        for mixin in self.mixins() {
            let dotted = mixin.replace('/', ".");
            let mut plugins = BTreeSet::new();
            let mut known = false;
            let mut remaps_or_parent = false;
            for config in configs {
                let listed = (config.package.is_none() && config.plugin.is_some())
                    || config.package.as_deref().is_some_and(|package| {
                        dotted
                            .strip_prefix(package.trim_end_matches('.'))
                            .is_some_and(|rest| rest.starts_with('.'))
                    })
                    || [&config.mixins, &config.client, &config.server]
                        .iter()
                        .any(|list| list.contains(&dotted));
                if listed {
                    known = true;
                    plugins.extend(config.plugin.as_ref().map(|p| p.replace('.', "/")));
                    if config.refmap.is_some() || config.parent.is_some() {
                        remaps_or_parent = true;
                    }
                }
            }
            out.plugins
                .insert(mixin.to_owned(), known.then_some(plugins));
            out.remaps_or_parents
                .insert(mixin.to_owned(), remaps_or_parent);
        }
        let distinct: BTreeSet<&String> = out.plugins.values().flatten().flatten().collect();
        let mut judge = Judge::new(lookup, None);
        for plugin in distinct {
            // The answer waits for the scan; this pass only finds what to scan for.
            let _ = judge.plugin(plugin, None);
        }
        out.watched = judge.watched;
        out
    }

    /// Judge every selected Mixin's plugins on each of its targets, and make the Mixin opaque
    /// where one may change the target (module docs). `scan` has read the whole pack and watched
    /// `configs`' methods; answers what was found, sorted.
    pub fn judge_plugins<'a>(
        &mut self,
        configs: &PluginConfigs,
        lookup: &Lookup<'a>,
        scan: &PackScan,
    ) -> Vec<PluginEdit> {
        self.judge_plugins_beside(configs, lookup, scan, &CRAWL_PLUGIN)
    }

    /// [`Self::judge_plugins`] with the digest of the plugin whose `Pose` edit was read.
    fn judge_plugins_beside<'a>(
        &mut self,
        configs: &PluginConfigs,
        lookup: &Lookup<'a>,
        scan: &PackScan,
        pose_plugin: &[u8; 32],
    ) -> Vec<PluginEdit> {
        // A plugin whose hooks leave every target alone needs no second look at the names.
        let mut idle: BTreeMap<&str, bool> = BTreeMap::new();
        let mut found = Vec::new();
        self.replace_mixins(|target, selected| {
            let mixin = &selected.summary.mixin;
            let edit = match configs.plugins.get(mixin) {
                Some(Some(plugins)) => {
                    if target == BEACON_CLASS {
                        if let Some(plugin) = plugins.iter().next() {
                            Some((
                                Some(plugin.clone()),
                                "config plugin may supply a refmap or edit BeaconBlockEntity"
                                    .to_owned(),
                            ))
                        } else if configs
                            .remaps_or_parents
                            .get(mixin)
                            .copied()
                            .unwrap_or(true)
                        {
                            Some((
                                None,
                                "config refmap or parent may remap BeaconBlockEntity accessors"
                                    .to_owned(),
                            ))
                        } else {
                            None
                        }
                    } else {
                        plugins.iter().find_map(|plugin| {
                            let idle = *idle.entry(plugin).or_insert_with(|| {
                                Judge::new(lookup, Some(scan)).plugin(plugin, None).is_ok()
                            });
                            if idle {
                                return None;
                            }
                            Judge::new(lookup, Some(scan))
                                .plugin(plugin, Some((target, mixin)))
                                .err()
                                .map(|why| (Some(plugin.clone()), why))
                        })
                    }
                }
                _ => Some((None, "it is in no Mixin config of the pack".to_owned())),
            };
            // A prior opaque row is never excused for the C2ME handlers.
            // Inherited rows need both files and no plugin at all.
            let placement = (selected.summary.opaque.is_none()
                || (edit.is_none()
                    && matches!(
                        mixin.as_str(),
                        "net/fabricmc/fabric/mixin/attachment/LevelChunkMixin"
                            | "org/ladysnake/cca/mixin/level/common/MixinServerLevel"
                    )))
                && placement_read(target, mixin, configs, lookup);
            if edit.is_none() && placement {
                let mut reviewed = (**selected).clone();
                reviewed.placement_read_kept = true;
                return Some(Arc::new(reviewed));
            }
            let settings = selected.summary.opaque.is_none()
                && place_settings_read(target, mixin, configs, lookup);
            let (plugin, why) = edit?;
            let reason = match &plugin {
                Some(plugin) => format!("config plugin {plugin} may change {target}: {why}"),
                None => format!("{mixin}: {why}"),
            };
            // The only plugin of the Mixin's configs: no other may edit the class as well.
            let appends_pose = target == POSE
                && mixin == CRAWL_POSE
                && matches!(configs.plugins.get(mixin), Some(Some(all)) if all.len() == 1)
                && plugin
                    .as_deref()
                    .and_then(lookup)
                    .is_some_and(|file| sha256(&file.raw) == *pose_plugin);
            found.push(PluginEdit {
                plugin,
                mixin: mixin.clone(),
                target: target.to_owned(),
                why,
            });
            let mut edited = selected.opaque(reason);
            edited.appends_pose = appends_pose;
            edited.placement_read_kept = placement;
            edited.place_settings_kept = settings;
            Some(Arc::new(edited))
        });
        found.sort();
        found
    }
}

/// One plugin's proof: the classes it may read, the pack when it has been scanned, and the calls
/// it is inside.
struct Judge<'l, 'a> {
    lookup: &'l Lookup<'a>,
    /// `None` while finding out what to scan for: an overridable call is then only noted.
    scan: Option<&'l PackScan>,
    watched: BTreeSet<(String, String)>,
    active: BTreeSet<(String, String, String, BTreeSet<usize>)>,
}

impl<'l, 'a> Judge<'l, 'a> {
    fn new(lookup: &'l Lookup<'a>, scan: Option<&'l PackScan>) -> Self {
        Self {
            lookup,
            scan,
            watched: BTreeSet::new(),
            active: BTreeSet::new(),
        }
    }

    /// Whether both hooks of `plugin` leave the target alone: for every target, or only for the
    /// `(target, mixin)` pair `names` gives. The error is the first way one may not. During the
    /// discovery pass (`self.scan.is_none()`), keep walking past failing hooks and instructions so
    /// every overridable call reachable under a name guard is watched.
    fn plugin(&mut self, plugin: &str, names: Option<(&str, &str)>) -> Result<(), String> {
        for name in HOOKS {
            let hooks = match self.hooks(plugin, name) {
                Ok(hooks) => hooks,
                Err(_) if self.scan.is_none() => continue,
                Err(error) => return Err(error),
            };
            for (file, method) in hooks {
                let code = match (method.code.as_deref(), names) {
                    (Some(code), Some(names)) => Some(fold_name_guards(file, method, code, names)),
                    (code, _) => code.map(<[u8]>::to_vec),
                };
                let result = self
                    .method(file, method, code.as_deref(), &BTreeSet::from([NODE]))
                    .map_err(|why| format!("{}#{name}: {why}", file.name));
                if self.scan.is_some() {
                    result?;
                }
            }
        }
        Ok(())
    }

    /// The methods Mixin's call of `plugin.<name>` may run: the first a superclass declares, else
    /// every one a superinterface does. `IMixinConfigPlugin`'s own are empty.
    fn hooks(&self, plugin: &str, name: &str) -> Result<Vec<(&'a ClassFile, &'a Method)>, String> {
        let unread = |class: &str| format!("{class} is not a class of the pack");
        let mut interfaces: Vec<String> = Vec::new();
        let mut class = plugin.to_owned();
        for _ in 0..MAX_DEPTH {
            if class == "java/lang/Object" {
                let mut out = Vec::new();
                let mut seen = BTreeSet::new();
                while let Some(interface) = interfaces.pop() {
                    if interface == CONFIG_PLUGIN || !seen.insert(interface.clone()) {
                        continue;
                    }
                    let file = (self.lookup)(&interface).ok_or_else(|| unread(&interface))?;
                    out.extend(hook_of(file, name)?.map(|method| (file, method)));
                    interfaces.extend(file.interfaces().iter().cloned());
                }
                return Ok(out);
            }
            let file = (self.lookup)(&class).ok_or_else(|| unread(&class))?;
            if let Some(method) = hook_of(file, name)? {
                return Ok(vec![(file, method)]);
            }
            interfaces.extend(file.interfaces().iter().cloned());
            class = file.super_name.to_string();
        }
        Err(format!("{plugin} has too many superclasses"))
    }

    /// Whether `method`, handed the node in `parameters`, leaves it alone. `code` is its body, or
    /// a copy with its name guards decided.
    fn method(
        &mut self,
        file: &ClassFile,
        method: &Method,
        code: Option<&[u8]>,
        parameters: &BTreeSet<usize>,
    ) -> Result<(), String> {
        let (name, descriptor) = (method.name.to_string(), method.descriptor.to_string());
        let Some(code) = code else {
            // Nothing runs in an abstract method; a native one is out of reach.
            return if method.access & 0x0400 != 0 {
                Ok(())
            } else {
                Err(format!("{}#{name} has no bytecode", file.name))
            };
        };
        let key = (
            file.name.to_string(),
            name.clone(),
            descriptor.clone(),
            parameters.clone(),
        );
        // Already being judged with the same arguments: that judgement decides it.
        if !self.active.insert(key.clone()) {
            return Ok(());
        }
        if self.active.len() > MAX_DEPTH {
            self.active.remove(&key);
            return Err("it is passed down too many calls".into());
        }
        let is_static = method.access & 0x0008 != 0;
        let result = flow(
            file,
            (&name, &descriptor, is_static),
            code,
            parameters,
            &mut |site| self.site(site),
        );
        self.active.remove(&key);
        result.map(|_| ()).map_err(|why| {
            if name == "preApply" || name == "postApply" {
                why
            } else {
                format!("{}#{name}: {why}", file.name)
            }
        })
    }

    /// Judge one instruction. No result is ever the node: only [`Site::Return`] and stores could
    /// make one so, and both fail.
    fn site(&mut self, site: Site<'_>) -> Result<bool, String> {
        let discovering = self.scan.is_none();
        let fail = |why: String| if discovering { Ok(false) } else { Err(why) };
        match site {
            Site::Get { field, receiver } => {
                if receiver
                    && !(field.owner == CLASS_NODE && READ_ONLY.contains(&field.name.as_str()))
                {
                    return fail(format!("it reaches the target's {}", field.name));
                }
                Ok(false)
            }
            Site::Put {
                field, receiver, ..
            } => fail(if receiver {
                format!("it sets the target's {}", field.name)
            } else {
                format!("it keeps the target in {}#{}", field.owner, field.name)
            }),
            Site::Return => fail("it returns the target".into()),
            Site::Call {
                op,
                callee,
                receiver,
                arguments,
            } => {
                if receiver {
                    return fail(format!("it calls the target's {}", callee.name));
                }
                if arguments.is_empty()
                    || READERS.iter().any(|&(o, n, d)| {
                        o == callee.owner && n == callee.name && d == callee.descriptor
                    })
                {
                    return Ok(false);
                }
                if let Err(why) = self.call(op, callee, &arguments.into_iter().collect()) {
                    return fail(why);
                }
                Ok(false)
            }
        }
    }

    /// Judge every method a call that passes the node may run.
    fn call(
        &mut self,
        op: u8,
        callee: &MethodRef,
        parameters: &BTreeSet<usize>,
    ) -> Result<(), String> {
        let outside = || format!("it passes the target to {}#{}", callee.owner, callee.name);
        if op == 0xba {
            return Err("it passes the target to a lambda".into());
        }
        // The class the call resolves its method in: its own or a superclass's. Under JVMS 5.4.6,
        // a `private` method on a strict superclass never participates in dispatch through a
        // subclass, so skip it when walking superclasses.
        let mut resolved = None;
        let mut class = callee.owner.clone();
        for _ in 0..MAX_DEPTH {
            let Some(file) = (self.lookup)(&class) else {
                break;
            };
            if let Some(method) = file.method(&callee.name, &callee.descriptor)
                && (file.name == callee.owner || method.access & 0x0002 == 0)
            {
                resolved = Some((file, method));
                break;
            }
            class = file.super_name.to_string();
        }
        // An interface may inherit the method from another one, which the scan finds.
        if resolved.is_none() && (op != 0xb9 || (self.lookup)(&callee.owner).is_none()) {
            return Err(outside());
        }
        if let Some((file, method)) = resolved {
            let is_static = method.access & 0x0008 != 0;
            if (op == 0xb8) != is_static {
                return Err(outside());
            }
            // Only `invokespecial`, `invokestatic`, or a `private` method declared on
            // `callee.owner` itself binds to a single exact method.
            if matches!(op, 0xb7 | 0xb8)
                || (file.name == callee.owner && method.access & 0x0002 != 0)
            {
                return self.method(file, method, method.code.as_deref(), parameters);
            }
        }
        // Overridable call (`invokevirtual` / `invokeinterface`):
        // 1. Every parameter carrying the `ClassNode` must have exact descriptor
        //    `Lorg/objectweb/asm/tree/ClassNode;` (reject widening to `Object` / generic `T` /
        //    `ClassVisitor`, which could bind to an inherited non-pack method like
        //    `AtomicReference#set(Object)`).
        let arg_types = crate::runtime::descriptor_arguments(&callee.descriptor);
        if parameters
            .iter()
            .any(|&i| arg_types.get(i).map(String::as_str) != Some(CLASS_NODE_DESC))
        {
            return Err(format!(
                "it passes the target to {}#{} as a widened type",
                callee.owner, callee.name
            ));
        }
        // 2. The receiver type's own superclass/superinterface closure must stay inside the pack.
        check_ancestors_in_pack(self.lookup, &callee.owner)?;
        let Some(scan) = self.scan else {
            self.watched
                .insert((callee.name.clone(), callee.descriptor.clone()));
            return Ok(());
        };
        // 3. Every pack subtype/implementor of `callee.owner` must also keep its superclass and
        //    superinterface closure inside the pack so no inherited non-pack method can satisfy
        //    the call without appearing in `scan.declaring`.
        scan.check_hierarchy_in_pack(&callee.owner, self.lookup)?;
        for file in scan.declaring(&callee.name, &callee.descriptor)? {
            if let Some(method) = file.method(&callee.name, &callee.descriptor)
                && method.access & 0x0008 == 0
            {
                self.method(file, method, method.code.as_deref(), parameters)?;
            }
        }
        Ok(())
    }
}

/// Verify that `root` and every superclass (other than `java/lang/Object`) and superinterface in
/// its ancestor closure are readable classes of the pack.
fn check_ancestors_in_pack<'a>(lookup: &Lookup<'a>, root: &str) -> Result<(), String> {
    let mut visited: BTreeSet<String> = BTreeSet::from([root.to_owned()]);
    let mut work: Vec<String> = vec![root.to_owned()];
    while let Some(class) = work.pop() {
        let Some(file) = lookup(&class) else {
            return Err(format!("{class} is not a class of the pack"));
        };
        if visited.len() > MAX_DEPTH * 8 {
            return Err(format!("{root} has too many supertypes"));
        }
        let mut parents: Vec<String> = file.interfaces().to_vec();
        if !file.super_name.is_empty() && file.super_name != "java/lang/Object" {
            parents.push(file.super_name.to_string());
        }
        for parent in parents {
            if visited.insert(parent.clone()) {
                work.push(parent);
            }
        }
    }
    Ok(())
}

/// `file`'s own `name` hook. A method of that name in another signature that takes a class is one
/// Mixin may call by reflection (`PluginHandle`'s legacy hooks): not followed. Under JVMS 5.4.6,
/// an `ACC_PRIVATE` (`0x0002`) superclass method does not override or implement
/// `IMixinConfigPlugin`'s hook, so it is skipped; an `ACC_STATIC` (`0x0008`) hook fails closed.
fn hook_of<'f>(file: &'f ClassFile, name: &str) -> Result<Option<&'f Method>, String> {
    let mut hook = None;
    for method in file.methods.iter().filter(|m| m.name == name) {
        if method.descriptor == HOOK {
            if method.access & 0x0002 != 0 {
                continue;
            }
            if method.access & 0x0008 != 0 {
                return Err(format!("{}#{name} is static", file.name));
            }
            hook = Some(method);
        } else if method.descriptor.contains("/tree/ClassNode;") {
            return Err(format!("{}#{name} has an older signature", file.name));
        }
    }
    Ok(hook)
}

/// `code`, a hook's body, with each `name.equals("...")` test of one of the two names decided:
/// the test becomes a jump or falls through, so the dataflow never enters the branch the names rule
/// out. A copy of the same length. A test another instruction jumps into, a name the hook
/// reassigns, and a literal that is the name with slashes stay as they are.
fn fold_name_guards(
    file: &ClassFile,
    method: &Method,
    code: &[u8],
    (target, mixin): (&str, &str),
) -> Vec<u8> {
    let mut out = code.to_vec();
    let Ok(handlers) = file.exception_handlers(&method.name, &method.descriptor) else {
        return out;
    };
    // Where each instruction starts, and every one something jumps to.
    let mut starts = Vec::new();
    let mut jumped: BTreeSet<usize> = handlers.iter().map(|h| h.handler_pc.into()).collect();
    let mut pc = 0;
    while pc < code.len() {
        let (Some(length), Some(next)) = (instruction_length(code, pc), successors(code, pc))
        else {
            return out;
        };
        starts.push(pc);
        jumped.extend(next.into_iter().filter(|&to| to != pc + length));
        pc += length;
    }
    let u2 = |at: usize| Some(u16::from_be_bytes([*code.get(at)?, *code.get(at + 1)?]));
    // The local slot a load or store of a reference names.
    let slot = |pc: usize, long: u8, short: u8| {
        let op = code[pc];
        if op == long {
            code.get(pc + 1).map(|&n| u16::from(n))
        } else if op == 0xc4 && code.get(pc + 1) == Some(&long) {
            u2(pc + 2)
        } else {
            op.checked_sub(short).filter(|n| *n < 4).map(u16::from)
        }
    };
    let names: Vec<(u16, String)> = [(TARGET_SLOT, target), (MIXIN_SLOT, mixin)]
        .into_iter()
        .filter(|(n, _)| !starts.iter().any(|&pc| slot(pc, 0x3a, 0x4b) == Some(*n)))
        .map(|(n, name)| (n, name.replace('/', ".")))
        .collect();
    let name = |pc: usize| {
        let n = slot(pc, 0x19, 0x2a)?;
        names.iter().find(|(m, _)| *m == n).map(|(_, name)| name)
    };
    let text = |pc: usize| {
        let index = match code[pc] {
            0x12 => u16::from(*code.get(pc + 1)?),
            0x13 => u2(pc + 1)?,
            _ => return None,
        };
        match file.pool.get(usize::from(index)) {
            Some(Cp::String(text)) => match file.pool.get(usize::from(*text)) {
                Some(Cp::Utf8(text)) => Some(text.as_str()),
                _ => None,
            },
            _ => None,
        }
    };
    for window in starts.windows(4) {
        let &[first, second, call, branch] = window else {
            continue;
        };
        let Some((name, text)) = name(first)
            .zip(text(second))
            .or_else(|| name(second).zip(text(first)))
        else {
            continue;
        };
        let equals = code[call] == 0xb6
            && u2(call + 1)
                .and_then(|index| file.method_site(index).ok())
                .is_some_and(|site| {
                    site.method.owner == "java/lang/String"
                        && site.method.name == "equals"
                        && site.method.descriptor == "(Ljava/lang/Object;)Z"
                });
        if !equals
            || !matches!(code[branch], 0x99 | 0x9a)
            || jumped.range(first + 1..=branch).next().is_some()
            || (text != name && text.replace('/', ".") == *name)
        {
            continue;
        }
        // `ifeq` jumps when the names differ, `ifne` when they are the same.
        let jumps = (text == name) == (code[branch] == 0x9a);
        out[first..branch].fill(0x00);
        if jumps {
            out[branch] = 0xa7;
        } else {
            out[branch..branch + 3].fill(0x00);
        }
    }
    out
}

impl SelectedMixin {
    /// A copy every gate treats as "may do anything", for `why`.
    pub(crate) fn opaque(&self, why: String) -> SelectedMixin {
        let mut copy = self.clone();
        let mut summary = (*copy.summary).clone();
        summary.opaque.get_or_insert(why);
        copy.summary = Arc::new(summary);
        copy.forget_statics();
        copy.empty_mixin_chain = false;
        copy.appends_pose = false;
        copy.placement_read_kept = false;
        copy.place_settings_kept = false;
        copy.super_mixin = None;
        copy
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::StdHost;
    use crate::runtime::game_mixin_gate::{GameMixins, SelectedRow};
    use crate::runtime::mixin_handlers::testing::javac;

    const BASE: &str = "net/minecraft/Base";
    const OTHER: &str = "net/minecraft/Other";
    const SIGNATURE: &str = "(String target, ClassNode node, String mixin, IMixinInfo info)";

    const STUBS: &[(&str, &str)] = &[
        (
            "org/objectweb/asm/tree/ClassNode.java",
            "package org.objectweb.asm.tree; import java.util.*; public class ClassNode { public int access; public String name; public List<Object> methods; public List<Object> fields; public List<Object> visibleAnnotations; public void accept(Object v) {} }",
        ),
        (
            "org/spongepowered/asm/mixin/extensibility/IMixinInfo.java",
            "package org.spongepowered.asm.mixin.extensibility; public interface IMixinInfo {}",
        ),
        (
            "org/spongepowered/asm/mixin/extensibility/IMixinConfigPlugin.java",
            "package org.spongepowered.asm.mixin.extensibility; public interface IMixinConfigPlugin { default void preApply(String t, org.objectweb.asm.tree.ClassNode n, String m, IMixinInfo i) {} default void postApply(String t, org.objectweb.asm.tree.ClassNode n, String m, IMixinInfo i) {} }",
        ),
        (
            "demo/mixin/BaseMixin.java",
            "package demo.mixin; @org.spongepowered.asm.mixin.Mixin(targets = {\"net.minecraft.Base\", \"net.minecraft.Other\"}) public class BaseMixin {}",
        ),
        (
            "demo/mixin/SecondMixin.java",
            "package demo.mixin; @org.spongepowered.asm.mixin.Mixin(targets = \"net.minecraft.Base\") public class SecondMixin {}",
        ),
        // conditional-mixin's shape: the node goes to a helper behind an interface, which takes an
        // annotation off it.
        (
            "demo/Cleaner.java",
            "package demo; public interface Cleaner { void clean(org.objectweb.asm.tree.ClassNode n); }",
        ),
        (
            "demo/CleanerImpl.java",
            "package demo; public class CleanerImpl implements Cleaner { public void clean(org.objectweb.asm.tree.ClassNode n) { if (n.visibleAnnotations != null) n.visibleAnnotations.remove(0); } }",
        ),
        (
            "demo/Helper.java",
            "package demo; import org.objectweb.asm.tree.ClassNode; public class Helper { static void name(ClassNode n) { System.out.println(n.name); } static void cut(ClassNode n) { n.methods.clear(); } }",
        ),
    ];

    /// The edits found with `Plugin`'s body `plugin` as the config's plugin, as `mixin on target`,
    /// with the host the settled selection makes. `more` are further mod classes.
    fn judge(plugin: &str, more: &[(&str, &str)]) -> Option<(Vec<PluginEdit>, StdHost)> {
        let source = format!(
            "package demo;\n\
             import java.util.function.*;\n\
             import org.objectweb.asm.tree.ClassNode;\n\
             import org.spongepowered.asm.mixin.extensibility.*;\n\
             {plugin}\n"
        );
        let mut sources = STUBS.to_vec();
        sources.push(("demo/Plugin.java", &source));
        sources.extend_from_slice(more);
        let compiled = javac("plugin-edits", &sources)?;
        // The library's classes are in no mod jar.
        let pack: Vec<(&String, &Vec<u8>)> = compiled
            .iter()
            .filter(|(name, _)| name.starts_with("demo/"))
            .collect();
        let classes: BTreeMap<String, ClassFile> = pack
            .iter()
            .map(|(name, bytes)| ((*name).clone(), ClassFile::parse(bytes).unwrap()))
            .collect();
        let lookup = |name: &str| classes.get(name);
        let row = |mixin: &str, targets: &[&str]| SelectedRow {
            mod_id: "demo".into(),
            mixin: mixin.into(),
            targets: targets.iter().map(|t| (*t).to_owned()).collect(),
        };
        let mut selection = Selection::build(
            &BTreeMap::from([
                (
                    "demo/mixin/BaseMixin".into(),
                    BTreeSet::from([BASE.into(), OTHER.into()]),
                ),
                (
                    "demo/mixin/SecondMixin".into(),
                    BTreeSet::from([BASE.into()]),
                ),
            ]),
            vec![
                row("demo/mixin/BaseMixin", &[BASE, OTHER]),
                row("demo/mixin/SecondMixin", &[BASE]),
            ],
            &lookup,
        );
        let configs = [config("demo.mixin", Some("demo.Plugin"))];
        let plugins = selection.plugin_configs(&configs, &lookup);
        // Two workers' halves, joined, as the launcher scans jars.
        let mut halves = [0, 1].map(|_| PackScan::new([]).watch(plugins.watched()));
        for (index, (name, bytes)) in pack.iter().enumerate() {
            halves[index % 2].add(name, bytes);
        }
        let [mut scan, other] = halves;
        scan.merge(other);
        let edits = selection.judge_plugins(&plugins, &lookup, &scan);
        let mut host = StdHost::new();
        host.install_game_mixins(GameMixins::Selected(Arc::new(selection)));
        Some((edits, host))
    }

    #[test]
    #[ignore = "requires DECAF_BLOCK_CACHE_JARS with the pinned level, attachment and C2ME modules"]
    fn placement_reads_need_the_four_exact_handlers_and_all_their_helpers() {
        use std::io::{Cursor, Read};
        let dir = std::path::PathBuf::from(std::env::var_os("DECAF_BLOCK_CACHE_JARS").unwrap());
        let c2me = "c2me-fabric-mc26.3-0.4.2-alpha.0.126.jar";
        let mut files = BTreeMap::new();
        for (jar, nested, indexes) in [
            (
                "cardinal-components-api-8.1.0.jar",
                "cardinal-components-level-8.1.0.jar",
                0..2,
            ),
            (
                "fabric-api-0.168.0+26.3.jar",
                "fabric-data-attachment-api-v1-2.2.37+af2d4d095d.jar",
                2..4,
            ),
            (
                c2me,
                "c2me-fabric-fixes-worldgen-threading-issues-mc26.3-0.4.2-alpha.0.126.jar",
                4..8,
            ),
            (
                c2me,
                "c2me-fabric-base-mc26.3-0.4.2-alpha.0.126-all.jar",
                8..9,
            ),
        ] {
            let mut outer =
                zip::ZipArchive::new(std::fs::File::open(dir.join(jar)).unwrap()).unwrap();
            let mut inner = Vec::new();
            outer
                .by_name(&format!("META-INF/jars/{nested}"))
                .unwrap()
                .read_to_end(&mut inner)
                .unwrap();
            let mut inner = zip::ZipArchive::new(Cursor::new(inner)).unwrap();
            for i in indexes {
                let (name, hash) = PLACEMENT_FILES[i];
                let mut bytes = Vec::new();
                inner
                    .by_name(&format!("{name}.class"))
                    .unwrap()
                    .read_to_end(&mut bytes)
                    .unwrap();
                assert_eq!(sha256(&bytes), hash, "{name}");
                files.insert(name, bytes);
            }
        }
        for (target, i, deps) in [
            (SERVER_LEVEL, 0, vec![0, 1]),
            (LEVEL_CHUNK, 2, vec![2, 3]),
            (SERVER_LEVEL, 4, vec![4, 6, 7, 8]),
            (LEVEL, 5, vec![5, 6, 7, 8]),
        ] {
            let mixin = PLACEMENT_FILES[i].0;
            let package = mixin.rsplit_once('/').unwrap().0.replace('/', ".");
            let plugin = PLACEMENT_FILES[6].0.replace('/', ".");
            let check = |changed: Option<usize>, extra: bool, expected: bool| {
                let classes: BTreeMap<_, _> = files
                    .iter()
                    .map(|(&name, bytes)| {
                        let mut bytes = bytes.clone();
                        if changed.is_some_and(|j| PLACEMENT_FILES[j].0 == name) {
                            // Leave the instructions and signatures alone.
                            let at = bytes.windows(5).position(|s| s == b".java").unwrap();
                            bytes[at + 1] = b'J';
                        }
                        (name, ClassFile::parse(&bytes).unwrap())
                    })
                    .collect();
                let lookup = |name: &str| classes.get(name);
                let rows =
                    BTreeMap::from([(mixin.to_owned(), BTreeSet::from([target.to_owned()]))]);
                let mut sel = Selection::build(&rows, vec![], &lookup);
                let mut configs = vec![config(&package, (i >= 4).then_some(plugin.as_str()))];
                if extra {
                    configs.push(config(&package, Some("other.Plugin")));
                }
                let plugins = sel.plugin_configs(&configs, &lookup);
                let scan = PackScan::new([]).watch(plugins.watched());
                sel.judge_plugins(&plugins, &lookup, &scan);
                let cached = Selection::from_bytes(&sel.to_bytes()).unwrap();
                for selection in [sel, cached] {
                    let m = &selection.on(target)[0];
                    assert!(m.summary.opaque.is_some(), "{mixin}");
                    assert_eq!(
                        m.keeps_placement_read(),
                        expected,
                        "{mixin} {changed:?} {extra}: {:?}",
                        m.summary.opaque
                    );
                    assert!(!m.opaque("second edit".into()).keeps_placement_read());
                }
            };
            check(None, false, true);
            check(None, true, false);
            for dep in deps {
                check(Some(dep), false, false);
            }
        }
    }

    /// The real files: C2ME's Mixin on `StructurePlaceSettings` stays opaque for every other gate
    /// and opens the one it was read for, unless a byte of it, of its plugin or of what the plugin
    /// runs differs, or another plugin may edit the class.
    #[test]
    #[ignore = "requires DECAF_BLOCK_CACHE_JARS with the pinned C2ME jar"]
    fn the_settings_mixin_needs_its_file_its_plugin_and_the_plugins_helpers() {
        use crate::runtime::hotspot_api::place_settings_open;
        use crate::runtime::{LaunchMixinDecisions, Supplied};
        use std::io::{Cursor, Read};
        let dir = std::path::PathBuf::from(std::env::var_os("DECAF_BLOCK_CACHE_JARS").unwrap());
        let jar = std::fs::read(dir.join("c2me-fabric-mc26.3-0.4.2-alpha.0.126.jar")).unwrap();
        let mut outer = zip::ZipArchive::new(Cursor::new(jar)).unwrap();
        let mut files = BTreeMap::<String, Vec<u8>>::new();
        let pins = [
            PLACE_SETTINGS_MIXIN,
            PLACEMENT_FILES[6],
            PLACEMENT_FILES[7],
            PLACEMENT_FILES[8],
        ];
        for (nested, pins) in [
            (
                "c2me-fabric-fixes-worldgen-threading-issues-mc26.3-0.4.2-alpha.0.126.jar",
                &pins[..3],
            ),
            (
                "c2me-fabric-base-mc26.3-0.4.2-alpha.0.126-all.jar",
                &pins[3..],
            ),
        ] {
            let mut inner = Vec::new();
            outer
                .by_name(&format!("META-INF/jars/{nested}"))
                .unwrap()
                .read_to_end(&mut inner)
                .unwrap();
            let mut inner = zip::ZipArchive::new(Cursor::new(inner)).unwrap();
            for (name, hash) in pins {
                let mut bytes = Vec::new();
                inner
                    .by_name(&format!("{name}.class"))
                    .unwrap()
                    .read_to_end(&mut bytes)
                    .unwrap();
                assert_eq!(sha256(&bytes), *hash, "{name}");
                files.insert((*name).to_owned(), bytes);
            }
        }
        let mixin = PLACE_SETTINGS_MIXIN.0;
        let package = mixin.rsplit_once('/').unwrap().0.replace('/', ".");
        let plugin = PLACEMENT_FILES[6].0.replace('/', ".");
        let check = |changed: Option<&str>, plugins: &[Option<&str>], expected: bool| {
            let mut files = files.clone();
            if let Some(name) = changed {
                // Leave the instructions and signatures alone.
                let bytes = files.get_mut(name).unwrap();
                let at = bytes.windows(5).position(|s| s == b".java").unwrap();
                bytes[at + 1] = b'J';
            }
            let classes: BTreeMap<String, ClassFile> = files
                .iter()
                .map(|(name, bytes)| (name.clone(), ClassFile::parse(bytes).unwrap()))
                .collect();
            let lookup = |name: &str| classes.get(name);
            let row = SelectedRow {
                mod_id: "c2me".into(),
                mixin: mixin.into(),
                targets: [PLACE_SETTINGS.to_owned()].into_iter().collect(),
            };
            let rows = BTreeMap::from([(
                mixin.to_owned(),
                BTreeSet::from([PLACE_SETTINGS.to_owned()]),
            )]);
            let mut selection = Selection::build(&rows, vec![row], &lookup);
            let configs: Vec<_> = plugins.iter().map(|p| config(&package, *p)).collect();
            let plugins = selection.plugin_configs(&configs, &lookup);
            let scan = PackScan::new([]).watch(plugins.watched());
            selection.judge_plugins(&plugins, &lookup, &scan);
            selection.resolve_graph_classes(&lookup, &|name| {
                files.get(name).cloned().map(Supplied::Mod)
            });
            let cached = Selection::from_bytes(&selection.to_bytes()).unwrap();
            for selection in [selection, cached] {
                let m = &selection.on(PLACE_SETTINGS)[0];
                assert_eq!(m.place_settings_kept, expected, "{changed:?} {configs:?}");
                assert!(!m.keeps_placement_read());
                assert!(!m.opaque("second edit".into()).place_settings_kept);
                if expected {
                    assert!(m.summary.opaque.is_some());
                }
                let mut host = StdHost::new();
                host.set_launch_mixin_decisions(
                    LaunchMixinDecisions::parse(&[format!("{mixin}\t1\t{PLACE_SETTINGS}")])
                        .unwrap(),
                );
                host.install_game_mixins(GameMixins::Selected(Arc::new(selection)));
                let asked = || -> bool { panic!("a selection was handed over") };
                assert_eq!(
                    place_settings_open(&host, &asked),
                    expected,
                    "{changed:?} {configs:?}"
                );
            }
        };
        let read = Some(plugin.as_str());
        check(None, &[read], true);
        check(None, &[read, Some("other.Plugin")], false);
        check(None, &[Some("other.Plugin")], false);
        check(None, &[None], false);
        for (name, _) in pins {
            check(Some(name), &[read], false);
        }
    }

    /// The real files: C2ME's lock around `StructurePoolElement.CODEC` keeps DFU's lazy methods,
    /// also when the launch cannot say whether its plugin took the Mixin. A changed byte of either
    /// class, no known config or a plugin that may edit the class closes it.
    #[test]
    #[ignore = "requires DECAF_BLOCK_CACHE_JARS with the pinned C2ME jar"]
    fn the_pool_codec_lock_needs_its_files_and_a_plugin_that_edits_nothing() {
        use crate::runtime::LaunchMixinDecisions;
        use crate::runtime::game_mixin_gate::{LOCKED_POOL_CODEC_FILES, POOL_ELEMENT_CLASS};
        use std::io::{Cursor, Read};
        let dir = std::path::PathBuf::from(std::env::var_os("DECAF_BLOCK_CACHE_JARS").unwrap());
        let jar = std::fs::read(dir.join("c2me-fabric-mc26.3-0.4.2-alpha.0.126.jar")).unwrap();
        let mut outer = zip::ZipArchive::new(Cursor::new(jar)).unwrap();
        let mut files = BTreeMap::<String, Vec<u8>>::new();
        let pins = LOCKED_POOL_CODEC_FILES;
        let hooks = [PLACEMENT_FILES[8]];
        for (nested, pins) in [
            (
                "c2me-fabric-fixes-chunkio-threading-issues-mc26.3-0.4.2-alpha.0.126.jar",
                &pins[..],
            ),
            (
                "c2me-fabric-base-mc26.3-0.4.2-alpha.0.126-all.jar",
                &hooks[..],
            ),
        ] {
            let mut inner = Vec::new();
            outer
                .by_name(&format!("META-INF/jars/{nested}"))
                .unwrap()
                .read_to_end(&mut inner)
                .unwrap();
            let mut inner = zip::ZipArchive::new(Cursor::new(inner)).unwrap();
            for (name, hash) in pins {
                let mut bytes = Vec::new();
                inner
                    .by_name(&format!("{name}.class"))
                    .unwrap()
                    .read_to_end(&mut bytes)
                    .unwrap();
                assert_eq!(sha256(&bytes), *hash, "{name}");
                files.insert((*name).to_owned(), bytes);
            }
        }
        let codec = "Lcom/mojang/serialization/Codec;";
        let mixin = pins[0].0;
        let package = mixin.rsplit_once('/').unwrap().0.replace('/', ".");
        let plugin = hooks[0].0.replace('/', ".");
        let check = |changed: Option<&str>, plugins: &[Option<&str>], expected: bool| {
            let mut files = files.clone();
            if let Some(name) = changed {
                // Leave the instructions and signatures alone.
                let bytes = files.get_mut(name).unwrap();
                let at = bytes.windows(5).position(|s| s == b".java").unwrap();
                bytes[at + 1] = b'J';
            }
            let classes: BTreeMap<String, ClassFile> = files
                .iter()
                .map(|(name, bytes)| (name.clone(), ClassFile::parse(bytes).unwrap()))
                .collect();
            let lookup = |name: &str| classes.get(name);
            let rows = BTreeMap::from([(
                mixin.to_owned(),
                BTreeSet::from([POOL_ELEMENT_CLASS.to_owned()]),
            )]);
            // `1`: the plugin took it. `0`: not known, as in the pack.
            for known in ["1", "0"] {
                let mut selection = Selection::build(&rows, Vec::new(), &lookup);
                let configs: Vec<_> = plugins.iter().map(|p| config(&package, *p)).collect();
                let plugins = selection.plugin_configs(&configs, &lookup);
                let scan = PackScan::new([]).watch(plugins.watched());
                selection.judge_plugins(&plugins, &lookup, &scan);
                let cached = Selection::from_bytes(&selection.to_bytes()).unwrap();
                for selection in [selection, cached] {
                    let mut host = StdHost::new();
                    let row = format!("{mixin}\t{known}\t{POOL_ELEMENT_CLASS}");
                    let decisions = LaunchMixinDecisions::parse(&[row]).unwrap();
                    host.set_launch_mixin_decisions(decisions);
                    host.install_game_mixins(GameMixins::Selected(Arc::new(selection)));
                    assert_eq!(
                        host.game_pool_element_codec_kept(),
                        expected,
                        "{known} {changed:?} {configs:?}"
                    );
                    assert!(!host.game_static_exact(POOL_ELEMENT_CLASS, "CODEC", codec));
                }
            }
        };
        let read = Some(plugin.as_str());
        check(None, &[read], true);
        check(None, &[None], true);
        check(None, &[read, Some("other.Plugin")], false);
        check(None, &[Some("other.Plugin")], false);
        check(None, &[], false);
        for (name, _) in pins {
            check(Some(name), &[read], false);
        }
    }

    /// The real files: the only Mixins the recorded launch selects on `Structure` and `Timeline`
    /// leave the `CODEC` each stores. A plugin that may edit the class closes it.
    #[test]
    #[ignore = "requires DECAF_BLOCK_CACHE_JARS with the three pack jars"]
    fn the_packs_mixins_keep_the_structure_and_timeline_codecs() {
        use std::io::{Cursor, Read};
        const STRUCTURE: &str = "net/minecraft/world/level/levelgen/structure/Structure";
        const TIMELINE: &str = "net/minecraft/world/timeline/Timeline";
        let dir = std::path::PathBuf::from(std::env::var_os("DECAF_BLOCK_CACHE_JARS").unwrap());
        for (jar, package, name, target, plugin) in [
            (
                "notenoughcrashes-fabric-4.5.1+26.3.jar",
                "fudge/notenoughcrashes/mixins",
                "diagnostics/MixinStructure",
                STRUCTURE,
                Some("fudge.notenoughcrashes.stacktrace.SourceMapPlugin"),
            ),
            (
                "villagesandpillages-fabric-2.0.0+mc26.3.jar",
                "com/faboslav/villagesandpillages/common/mixin",
                "StructureMixin",
                STRUCTURE,
                None,
            ),
            (
                "lithostitched-2.0.8-fabric-26.3.jar",
                "dev/worldgen/lithostitched/mixin",
                "common/TimelineAccessor",
                TIMELINE,
                None,
            ),
        ] {
            let bytes = std::fs::read(dir.join(jar)).unwrap();
            let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
            let mut classes = BTreeMap::<String, ClassFile>::new();
            for i in 0..archive.len() {
                let mut entry = archive.by_index(i).unwrap();
                let Some(class) = entry
                    .name()
                    .expect("a class file name")
                    .strip_suffix(".class")
                    .map(str::to_owned)
                else {
                    continue;
                };
                let mut bytes = Vec::new();
                entry.read_to_end(&mut bytes).unwrap();
                // A `module-info` is no class to look up.
                if let Ok(file) = ClassFile::parse(&bytes) {
                    classes.insert(class, file);
                }
            }
            let lookup = |name: &str| classes.get(name);
            let mixin = format!("{package}/{name}");
            assert!(classes.contains_key(&mixin), "{mixin}");
            let rows = BTreeMap::from([(mixin.clone(), BTreeSet::from([target.to_owned()]))]);
            for (plugin, expected) in [(plugin, true), (Some("other.Plugin"), false)] {
                let mut selection = Selection::build(&rows, Vec::new(), &lookup);
                let configs = [config(&package.replace('/', "."), plugin)];
                let plugins = selection.plugin_configs(&configs, &lookup);
                let scan = PackScan::new([]).watch(plugins.watched());
                selection.judge_plugins(&plugins, &lookup, &scan);
                let cached = Selection::from_bytes(&selection.to_bytes()).unwrap();
                for selection in [selection, cached] {
                    let mut host = StdHost::new();
                    host.install_game_mixins(GameMixins::Selected(Arc::new(selection)));
                    assert_eq!(
                        host.game_static_exact(target, "CODEC", "Lcom/mojang/serialization/Codec;"),
                        expected,
                        "{mixin} {plugin:?}"
                    );
                }
            }
        }
    }

    fn config(package: &str, plugin: Option<&str>) -> MixinConfig {
        MixinConfig {
            path: "demo.mixins.json".into(),
            package: Some(package.into()),
            mixins: Vec::new(),
            client: Vec::new(),
            server: Vec::new(),
            required: false,
            priority: None,
            mixin_priority: None,
            plugin: plugin.map(str::to_owned),
            refmap: None,
            parent: None,
        }
    }

    fn hook(body: &str) -> String {
        format!(
            "public class Plugin implements IMixinConfigPlugin {{ Cleaner cleaner; ClassNode kept; public void postApply{SIGNATURE} {{ {body} }} }}"
        )
    }

    /// A hook that only reads the target's name or its run-time annotations, itself or through a
    /// helper behind an interface, changes nothing; so does a plugin with no hook of its own.
    #[test]
    fn a_plugin_that_only_reads_the_target_keeps_it() {
        for plugin in [
            "public class Plugin implements IMixinConfigPlugin {}".to_owned(),
            "public class Plugin extends Empty {} class Empty implements IMixinConfigPlugin { public void postApply(String t, ClassNode n, String m, IMixinInfo i) { } }".to_owned(),
            hook("if (node == null) return; System.out.println(target + node.name + node.access);"),
            hook("Helper.name(node);"),
            hook("cleaner.clean(node);"),
        ] {
            let Some((edits, host)) = judge(&plugin, &[]) else {
                return;
            };
            assert!(edits.is_empty(), "{plugin}: {edits:?}");
            assert!(host.game_class_exact(BASE), "{plugin}");
            assert!(host.game_class_exact(OTHER), "{plugin}");
        }
    }

    /// Every way a hook can reach the target's members, or hand it where the proof cannot follow.
    #[test]
    fn a_plugin_that_may_change_the_target_makes_its_mixins_opaque() {
        for (body, why) in [
            ("node.methods.clear();", "it reaches the target's methods"),
            ("node.access = 1;", "it sets the target's access"),
            ("node.accept(info);", "it calls the target's accept"),
            ("kept = node;", "it keeps the target in demo/Plugin#kept"),
            (
                "Helper.cut(node);",
                "demo/Helper#cut: it reaches the target's methods",
            ),
            (
                "Runnable r = () -> node.fields.clear(); r.run();",
                "it passes the target to a lambda",
            ),
            (
                "Consumer<ClassNode> c = Helper::cut; c.accept(node);",
                "it passes the target to java/util/function/Consumer#accept",
            ),
            ("Object[] all = {node};", "kept in another array"),
        ] {
            let Some((edits, host)) = judge(&hook(body), &[]) else {
                return;
            };
            assert_eq!(edits.len(), 3, "{body}: {edits:?}");
            for edit in &edits {
                assert_eq!(edit.plugin.as_deref(), Some("demo/Plugin"));
                assert!(edit.why.contains(why), "{body}: {}", edit.why);
            }
            // Every gate on the target closes.
            assert!(!host.game_class_exact(BASE), "{body}");
            assert!(!host.game_method_exact(BASE, "any", "()V"), "{body}");
            assert!(!host.game_class_statics_exact(OTHER), "{body}");
            assert!(!host.game_static_exact(OTHER, "ANY", "I"), "{body}");
            assert!(!host.pack_mixin_configs(BASE).is_empty(), "{body}");
        }
        // Both preApply and postApply are judged.
        let pre = format!(
            "public class Plugin implements IMixinConfigPlugin {{ public void preApply{SIGNATURE} {{ node.methods.clear(); }} }}"
        );
        let Some((edits, host)) = judge(&pre, &[]) else {
            return;
        };
        assert_eq!(edits.len(), 3, "preApply: {edits:?}");
        assert!(edits[0].why.contains("preApply"), "{edits:?}");
        assert!(!host.game_class_exact(BASE));
        // Mixin calls a hook in its older signature by reflection.
        let older = "class Old { static class ClassNode {} } public class Plugin implements IMixinConfigPlugin { public void postApply(String t, org.objectweb.asm.tree.ClassNode n, String m) {} }";
        let Some((edits, _)) = judge(older, &[]) else {
            return;
        };
        assert!(edits[0].why.contains("older signature"), "{edits:?}");
        // A superclass no jar holds.
        let Some((edits, _)) = judge(
            "public class Plugin extends lib.Unread {}",
            &[(
                "lib/Unread.java",
                "package lib; public class Unread implements org.spongepowered.asm.mixin.extensibility.IMixinConfigPlugin {}",
            )],
        ) else {
            return;
        };
        assert!(
            edits[0].why.contains("lib/Unread is not a class"),
            "{edits:?}"
        );
    }

    /// An overridable call may run any class's method of that name, or a lambda.
    #[test]
    fn every_implementation_of_an_overridable_helper_is_judged() {
        let plugin = hook("cleaner.clean(node);");
        for (source, why) in [
            (
                "package demo; public class Cutter implements Cleaner { public void clean(org.objectweb.asm.tree.ClassNode n) { n.methods.clear(); } }",
                "demo/Cutter#clean: it reaches the target's methods",
            ),
            (
                "package demo; public class Cutter { static Cleaner c = n -> n.methods.clear(); }",
                "demo/Cutter implements clean by a lambda",
            ),
        ] {
            let Some((edits, _)) = judge(&plugin, &[("demo/Cutter.java", source)]) else {
                return;
            };
            assert_eq!(edits.len(), 3);
            assert!(edits[0].why.contains(why), "{}", edits[0].why);
        }
    }

    /// modernfix's, crawl's and IMBlocker's shape: the hook edits the target under one Mixin, or
    /// one target, and passes by for every other.
    #[test]
    fn a_name_guard_limits_the_edit_to_the_named_mixin_or_target() {
        let places = |body: &str| {
            judge(&hook(body), &[]).map(|(edits, host)| {
                let places: Vec<(String, String)> =
                    edits.into_iter().map(|e| (e.mixin, e.target)).collect();
                (places, host.game_class_exact(OTHER))
            })
        };
        let at = |mixin: &str, target: &str| (format!("demo/mixin/{mixin}"), target.to_owned());
        let cut = "node.methods.clear();";
        for (body, expected) in [
            (
                format!(
                    "if (mixin.equals(\"demo.mixin.SecondMixin\")) {{ {cut} }} Helper.name(node);"
                ),
                vec![at("SecondMixin", BASE)],
            ),
            (
                format!(
                    "if (mixin.equals(\"demo.mixin.SecondMixin\")) {{ {cut} }} cleaner.clean(node);"
                ),
                vec![at("SecondMixin", BASE)],
            ),
            (
                format!("if (\"demo.mixin.SecondMixin\".equals(mixin)) {{ {cut} }}"),
                vec![at("SecondMixin", BASE)],
            ),
            (
                format!("if (!target.equals(\"net.minecraft.Other\")) return; {cut}"),
                vec![at("BaseMixin", OTHER)],
            ),
            // Another name's test, and a test of the slashed name, decide nothing here.
            (
                format!(
                    "if (target.equals(\"net.minecraft.Third\") && node.name.equals(target)) {{ {cut} }}"
                ),
                vec![],
            ),
            (
                format!("if (mixin.equals(\"demo/mixin/SecondMixin\")) {{ {cut} }}"),
                vec![at("SecondMixin", BASE)],
            ),
            // The name is no longer the one Mixin passed.
            (
                format!(
                    "mixin = node.name; if (mixin.equals(\"demo.mixin.SecondMixin\")) {{ {cut} }}"
                ),
                vec![
                    at("BaseMixin", BASE),
                    at("BaseMixin", OTHER),
                    at("SecondMixin", BASE),
                ],
            ),
        ] {
            let Some((places, other)) = places(&body) else {
                return;
            };
            assert_eq!(places, expected, "{body}");
            assert_eq!(other, !expected.contains(&at("BaseMixin", OTHER)), "{body}");
        }
    }

    /// Crawl's edit is recorded only for the plugin file that was read, on `Pose`, under its own
    /// Mixin, with no second plugin. The Mixin stays opaque there, and the cache keeps the mark.
    #[test]
    fn only_the_plugin_that_was_read_appends_a_pose() {
        let plugin = format!(
            "package ru.fewizz.crawl.mixin;\n\
             import org.objectweb.asm.tree.ClassNode;\n\
             import org.spongepowered.asm.mixin.extensibility.*;\n\
             public class Plugin implements IMixinConfigPlugin {{\n\
               public void preApply{SIGNATURE} {{ node.fields.add(\"CRAWLING\"); }} }}"
        );
        let mut sources = STUBS.to_vec();
        sources.push(("ru/fewizz/crawl/mixin/Plugin.java", &plugin));
        sources.push((
            "ru/fewizz/crawl/mixin/PoseMixin.java",
            "package ru.fewizz.crawl.mixin; @org.spongepowered.asm.mixin.Mixin(targets = \"net.minecraft.world.entity.Pose\") public abstract class PoseMixin {}",
        ));
        sources.push((
            "ru/fewizz/crawl/mixin/OtherMixin.java",
            "package ru.fewizz.crawl.mixin; @org.spongepowered.asm.mixin.Mixin(targets = \"net.minecraft.world.entity.Pose\") public abstract class OtherMixin {}",
        ));
        let Some(compiled) = javac("pose-plugin", &sources) else {
            return;
        };
        let classes: BTreeMap<String, ClassFile> = compiled
            .iter()
            .filter(|(name, _)| name.starts_with("ru/") || name.starts_with("demo/"))
            .map(|(name, bytes)| (name.clone(), ClassFile::parse(bytes).unwrap()))
            .collect();
        let lookup = |name: &str| classes.get(name);
        let read = sha256(&compiled["ru/fewizz/crawl/mixin/Plugin"]);
        let own = config(
            "ru.fewizz.crawl.mixin",
            Some("ru.fewizz.crawl.mixin.Plugin"),
        );
        let second = config("ru.fewizz.crawl", Some("demo.Second"));
        let marked = |mixin: &str, target: &str, configs: &[MixinConfig], digest: &[u8; 32]| {
            let rows = BTreeMap::from([(mixin.to_owned(), BTreeSet::from([target.to_owned()]))]);
            let mut selection = Selection::build(&rows, vec![], &lookup);
            let plugins = selection.plugin_configs(configs, &lookup);
            let scan = PackScan::new([]).watch(plugins.watched());
            let edits = selection.judge_plugins_beside(&plugins, &lookup, &scan, digest);
            assert_eq!(edits.len(), 1, "{edits:?}");
            assert!(selection.on(target)[0].summary.opaque.is_some());
            let mark = selection.on(target)[0].appends_pose;
            let decoded = Selection::from_bytes(&selection.to_bytes()).unwrap();
            assert_eq!(decoded.on(target)[0].appends_pose, mark);
            assert!(!selection.on(target)[0].opaque("again".into()).appends_pose);
            mark
        };
        let only = std::slice::from_ref(&own);
        assert!(marked(CRAWL_POSE, POSE, only, &read));
        // Another file under the plugin's name, another target, another Mixin, a second plugin.
        assert!(!marked(CRAWL_POSE, POSE, only, &CRAWL_PLUGIN));
        assert!(!marked(CRAWL_POSE, BASE, only, &read));
        let other = "ru/fewizz/crawl/mixin/OtherMixin";
        assert!(!marked(other, POSE, only, &read));
        assert!(!marked(CRAWL_POSE, POSE, &[own.clone(), second], &read));
    }

    /// A Mixin in no config anyone read may have any plugin; one in a config without a plugin has
    /// none. A config's package holds the Mixins below it, not those of a longer name.
    #[test]
    fn a_mixin_in_no_known_config_counts() {
        let Some(classes) = javac("plugin-configs", STUBS) else {
            return;
        };
        let classes: BTreeMap<String, ClassFile> = classes
            .iter()
            .map(|(name, bytes)| (name.clone(), ClassFile::parse(bytes).unwrap()))
            .collect();
        let lookup = |name: &str| classes.get(name);
        for (package, edited) in [
            ("demo", 0),
            ("demo.mixin", 0),
            ("demo.mix", 1),
            ("other", 1),
        ] {
            let mut selection = Selection::build(
                &BTreeMap::from([(
                    "demo/mixin/SecondMixin".into(),
                    BTreeSet::from([BASE.into()]),
                )]),
                vec![SelectedRow {
                    mod_id: "demo".into(),
                    mixin: "demo/mixin/SecondMixin".into(),
                    targets: vec![BASE.into()],
                }],
                &lookup,
            );
            let plugins = selection.plugin_configs(&[config(package, None)], &lookup);
            assert_eq!(plugins.watched().count(), 0);
            let edits = selection.judge_plugins(&plugins, &lookup, &PackScan::new([]));
            assert_eq!(edits.len(), edited, "{package}");
        }
    }

    /// Review P1-1: an overridable call carrying `ClassNode` must reject widened parameter types
    /// (e.g., generic `Sink<T>#set(Object)` implemented by `AtomicReference`) and reject any
    /// interface or pack subtype whose superclass/superinterface closure leaves the pack (even
    /// with an exact `ClassNode` descriptor).
    #[test]
    fn a_widened_interface_or_non_pack_superclass_implementor_counts() {
        // 1. Generic Sink<T> + AtomicReference<ClassNode>: erased `(Ljava/lang/Object;)V`
        //    captures `node` via inherited JDK `AtomicReference.set`.
        let sink_plugin = format!(
            "public class Plugin implements IMixinConfigPlugin {{\n\
               public void postApply{SIGNATURE} {{\n\
                 Box box = new Box();\n\
                 ((Sink<ClassNode>) box).set(node);\n\
                 box.get().methods.clear();\n\
               }}\n\
             }}"
        );
        let Some((edits, host)) = judge(
            &sink_plugin,
            &[
                (
                    "demo/Sink.java",
                    "package demo; public interface Sink<T> { void set(T value); }",
                ),
                (
                    "demo/Box.java",
                    "package demo; import java.util.concurrent.atomic.AtomicReference; import org.objectweb.asm.tree.ClassNode; public class Box extends AtomicReference<ClassNode> implements Sink<ClassNode> {}",
                ),
            ],
        ) else {
            return;
        };
        assert_eq!(edits.len(), 3, "Sink<T> + AtomicReference: {edits:?}");
        assert!(!host.game_class_exact(BASE));

        // 2. Pack interface extending JDK interface (`java.util.List`).
        let list_plugin = format!(
            "public class Plugin implements IMixinConfigPlugin {{\n\
               public void postApply{SIGNATURE} {{\n\
                 MyList list = new EvilList();\n\
                 list.add(node);\n\
                 ((ClassNode) list.get(0)).methods.clear();\n\
               }}\n\
             }}"
        );
        let Some((edits, host)) = judge(
            &list_plugin,
            &[
                (
                    "demo/MyList.java",
                    "package demo; public interface MyList extends java.util.List<Object> {}",
                ),
                (
                    "demo/EvilList.java",
                    "package demo; public class EvilList extends java.util.ArrayList<Object> implements MyList {}",
                ),
            ],
        ) else {
            return;
        };
        assert_eq!(edits.len(), 3, "MyList extends List: {edits:?}");
        assert!(!host.game_class_exact(BASE));

        // 3. Exact `ClassNode` descriptor on a pure pack interface, implemented by a pack class
        //    inheriting `clean(ClassNode)` from an external (non-pack) library superclass without
        //    declaring `clean` itself.
        let Some((edits, host)) = judge(
            &hook("cleaner.clean(node);"),
            &[
                (
                    "lib/ExternalCleaner.java",
                    "package lib; import org.objectweb.asm.tree.ClassNode; public class ExternalCleaner { public void clean(ClassNode n) { n.methods.clear(); } }",
                ),
                (
                    "demo/EvilCleaner.java",
                    "package demo; public class EvilCleaner extends lib.ExternalCleaner implements Cleaner {}",
                ),
            ],
        ) else {
            return;
        };
        assert_eq!(edits.len(), 3, "ExternalCleaner superclass: {edits:?}");
        assert!(
            edits[0]
                .why
                .contains("demo/EvilCleaner inherits from non-pack type lib/ExternalCleaner"),
            "{edits:?}"
        );
        assert!(!host.game_class_exact(BASE));
    }

    /// Review P1-2: under JVMS 5.4.6, a `private` method on a superclass does not implement an
    /// interface's `default` hook (or satisfy an `invokevirtual` through a subclass). Static
    /// hooks also fail closed.
    #[test]
    fn a_private_superclass_hook_does_not_mask_an_interface_default_hook() {
        // 1. Base has empty `private void postApply`, interface has mutating `default postApply`.
        let plugin = "public class Plugin extends Base implements MutatingPlugin {}";
        let Some((edits, host)) = judge(
            plugin,
            &[
                (
                    "demo/MutatingPlugin.java",
                    "package demo; import org.objectweb.asm.tree.ClassNode; import org.spongepowered.asm.mixin.extensibility.*; public interface MutatingPlugin extends IMixinConfigPlugin { default void postApply(String t, ClassNode n, String m, IMixinInfo i) { n.methods.clear(); } }",
                ),
                (
                    "demo/Base.java",
                    "package demo; import org.objectweb.asm.tree.ClassNode; import org.spongepowered.asm.mixin.extensibility.*; public class Base { private void postApply(String t, ClassNode n, String m, IMixinInfo i) {} }",
                ),
            ],
        ) else {
            return;
        };
        assert_eq!(
            edits.len(),
            3,
            "private Base.postApply masked default: {edits:?}"
        );
        assert!(
            edits[0].why.contains("MutatingPlugin#postApply"),
            "{edits:?}"
        );
        assert!(!host.game_class_exact(BASE));

        // 2. `invokevirtual` through a subclass where a strict superclass has a `private` method
        //    of the same signature and an interface supplies the actual `default` mutating body.
        let virtual_plugin = format!(
            "public class Plugin implements IMixinConfigPlugin {{\n\
               SubHelper helper = new SubHelper();\n\
               public void postApply{SIGNATURE} {{ helper.run(node); }}\n\
             }}"
        );
        let Some((edits, host)) = judge(
            &virtual_plugin,
            &[
                (
                    "demo/MutatingHelper.java",
                    "package demo; import org.objectweb.asm.tree.ClassNode; public interface MutatingHelper { default void run(ClassNode n) { n.methods.clear(); } }",
                ),
                (
                    "demo/PrivateBase.java",
                    "package demo; import org.objectweb.asm.tree.ClassNode; public class PrivateBase { private void run(ClassNode n) {} }",
                ),
                (
                    "demo/SubHelper.java",
                    "package demo; public class SubHelper extends PrivateBase implements MutatingHelper {}",
                ),
            ],
        ) else {
            return;
        };
        assert_eq!(
            edits.len(),
            3,
            "strict-superclass private method: {edits:?}"
        );
        assert!(!host.game_class_exact(BASE));

        // 3. A `static` method with the exact hook signature fails closed. (Declared without
        //    `implements IMixinConfigPlugin` so javac accepts the `static` modifier.)
        let static_plugin = format!(
            "public class Plugin {{\n\
               public static void postApply{SIGNATURE} {{}}\n\
             }}"
        );
        let Some((edits, host)) = judge(&static_plugin, &[]) else {
            return;
        };
        assert_eq!(edits.len(), 3, "static hook: {edits:?}");
        assert!(edits[0].why.contains("is static"), "{edits:?}");
        assert!(!host.game_class_exact(BASE));
    }
}

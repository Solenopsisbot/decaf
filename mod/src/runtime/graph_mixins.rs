//! Mixins on the state graph's classes that leave every graph answer as it was (lane E1).
//!
//! Decaf answers a block's state graph (`stateDefinition`, `any`, `setValue`, `hasProperty`, ...)
//! from a model of vanilla. `hotspot_api/blocks/hooks.rs` counts those answers instead while a
//! selected Mixin rewrites the graph's classes, because it cannot tell from the bytecode alone
//! that a rewrite computes the same thing. ferritecore and modernfix rewrite them for speed and
//! memory, and were shown on the real game to compute the same thing. This module recognises
//! exactly those Mixins, by content.
//!
//! # What was shown, and how
//!
//! `hj-scratch/e1-equivalent/` holds the oracle: real Fabric Loader 0.20.1, the 26.3 server and
//! Java 25.0.5, with each mod's real config plugin. It walks every block's whole graph (every
//! state, every property, every value, by identity), the exceptions of bad arguments, and
//! synthetic definitions, and compares with vanilla. Every config value the pinned code reads was
//! run (ferritecore's `compactFastMap` and `replacePropertyMap` in all four combinations; the
//! options that switch the Mixins off give vanilla), so nothing here asks for a config value.
//!
//! One answer does differ: with ferritecore, `getValue` and its relatives return a new `Integer`
//! per call above 127, where vanilla returns one object. The host answers `getValue` for the
//! captured `BlockStateProperties` and for properties a mod created with a maximum of 25 at most,
//! all inside `Integer`'s cache. `StdHost::state_value` answers no integer outside it, whether
//! ferritecore is selected or not (`captured_integers_stay_inside_the_integer_cache`).
//!
//! ModernFix's `PropertyMixin` was compared apart from that oracle: real sponge-mixin wove it into the
//! real `Property`, and its equality, hash codes and synthetic definitions were vanilla's. The state
//! graph finds a property by `==`, and with every name interned the Mixin's `==` on names is
//! `String.equals`. `docs/hotspot/mixin.md` lists what else differs.
//!
//! # When the proof holds
//!
//! The table ([`GraphPins`], `graph_mixins_26_3.tsv`, written and checked by
//! `tools/graph_mixin_pins.py`) holds hashes and names only. A group of Mixins is proven when all
//! of this holds, and otherwise the graph counts as before:
//!
//! * `class`: every class the Mixins' code runs is, as this launch would load it, the exact file
//!   the oracle ran (SHA-256). Another version of the mod is another file.
//! * `with`: the Mixins it relies on are applied to their targets for sure. ferritecore's
//!   `FastMapStateHolderMixin` makes `initializeNeighbors` throw, and its `StateDefinitionMixin`
//!   is what stops the game from calling it.
//! * `private`: no other class of the launch names the group's own types and members, in either
//!   spelling (`a/B`, `a.B`). ferritecore adds public methods that replace a state's table and
//!   hands out its property array, so any class that names them could change a finished graph. A
//!   class that does name them but was read and found harmless is a `reader`, pinned by hash.
//! * The class scan must find no Mixin naming a pinned class. The effective selection must
//!   also be complete and empty there: a refmap can supply a target absent from the bytecode.
//! * `keep-method`, `keep-field`: no selected Mixin may change these game members, which the
//!   group's code relies on beyond the graph's own classes.
//! * `array-cache`: a separately pinned initializer stores only into its own arrays. Its exact
//!   bytes were read by hand, so the walk is not asked. None of its classes may name the protected
//!   field.
//! * `absent`: classes a pinned class would act on, had they been there. Not there means neither the
//!   mods nor the parent class path have it; a copy that cannot be read is not absent.
//! * No library class the pinned code uses, or that such a class may use, is one a mod replaces.
//! * Every config that may own a Mixin (below) maps no name, and its plugin's edits are harmless.
//!
//! # Shape Mixins
//!
//! A `recognise` row whose target is a shape class (`voxel_shape_gate`'s geometry classes) proves
//! something else: that the Mixin leaves the shape calls listed there as vanilla answers them. The
//! same conditions hold, `voxel_shape_gate.rs` says what was compared, and only that gate reads
//! these verdicts ([`StdHost::shape_mixin_proven`]).
//!
//! # Version Mixins
//!
//! A `recognise` row whose target is `SharedConstants` proves only what
//! [`StdHost::exact_version_query`] asks: that the Mixin leaves `DetectedVersion.BUILT_IN`'s name
//! and the detected version's data format as vanilla has them. Every other question about that
//! class ([`StdHost::game_method_exact`] included) still counts under it. The one exception is
//! [`StdHost::schema_flag_kept`], which also checks the Mixin's summary for that flag.
//!
//! Distant Horizons 3.4.0 sets `IS_RUNNING_IN_IDE` at the end of `<clinit>` and logs that through
//! a logger its merged initializer makes. Neither query reads the flag. The logger starts one
//! daemon thread, whose loop only resets log counters. Its chat level is off, so it never asks
//! for a client. Real sponge-mixin wove the real 26.3 class with the mod's own config, plugin and
//! refmap (`docs/hotspot/mixin.md`, "The version Mixin that changes no answer"). The classes of
//! the mod that ran are exactly the `class` rows, and its class loader found neither `absent` one.
//!
//! * `refmap`: the only refmap a config over the group's Mixins may name, by content. The pin tool
//!   checks that it has no entry for them, and Mixin then uses their selectors as written.
//!
//! # Whose config
//!
//! Real Mixin's prepared configs are the evidence ([`GraphEvidence::configs`]), not the config
//! files: they include `parent` configs and those a mod adds while it runs, the refmap a plugin or
//! Mixin's default names, and the plugin that runs. Mixin prepares a class once, for the first
//! config that names it, and drops it from every later one without a word. Which one is first
//! depends on priorities and on what each plugin returns, so every config whose package holds the
//! Mixin governs it here, listed or not. A config without a package owns no Mixin; if it names a
//! plugin that edits, nothing is harmless all the same. A config that is not known (another jar
//! supplies a different file first, say) could govern anything, so then nothing is harmless.
//!
//! What else is woven into the same graph class is still judged by `hooks.rs`, Mixin by Mixin: an
//! unknown Mixin beside a proven one counts.
//!
//! # Config plugins
//!
//! A config plugin's `preApply` and `postApply` receive the target's class node for each Mixin of
//! that config, and may edit it with no Mixin showing the edit. [`GraphVerdicts::harmless`] lists
//! the selected Mixins whose plugin provably edits nothing: the config names no plugin, both
//! bodies are a bare `return` where the plugin inherits or declares them, or the plugin's group is
//! pinned (modernfix's `postApply` edits `BlockStateBase` for one Mixin that this version does
//! not ship: an `absent` row).
//!
//! MoreCulling 1.9.2's plugin inherits both bodies from conditional-mixin 0.6.3, which the mod
//! nests. They do touch the class node, but only its run-time annotations: `preApply` remembers
//! the target's `@Restriction`, and `postApply` removes the one the Mixin merged in, or puts the
//! remembered one back. No method, field, interface or access flag changes, and no graph answer
//! reads an annotation. Its group pins the plugin and every conditional-mixin class it reaches.
//! They share no name with the mod, so a group that proves only a plugin, which nothing scans for,
//! may pin classes without its token; an unpinned one still ends the proof.
use crate::runtime::game_mixin_gate::{GameMixins, SelectedMixin, Selection, bounded, plain_inject};
use crate::runtime::hotspot_api::blocks::sha256::sha256;
use crate::runtime::mixin_handlers::{Point, Role};
use crate::runtime::voxel_shape_gate::is_shape_class;
use crate::runtime::{ClassFile, MixinConfig, StdHost};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, OnceLock};

/// The class whose methods the version answers rest on.
pub(crate) const SHARED_CONSTANTS: &str = "net/minecraft/SharedConstants";
pub(crate) const TABLE: &str = crate::runtime::vendored_graph_mixins_26_3_tsv::VENDORED_DATA;
const LITHIUM_BLOCK: &str = "net/caffeinemc/mods/lithium/mixin/shapes/blockstate_cache/BlockMixin";
const MIXIN: &str = "Lorg/spongepowered/asm/mixin/Mixin;";
/// `IMixinConfigPlugin.preApply` and `postApply`.
const PLUGIN_EDIT: &str = "(Ljava/lang/String;Lorg/objectweb/asm/tree/ClassNode;Ljava/lang/String;Lorg/spongepowered/asm/mixin/extensibility/IMixinInfo;)V";
/// Superclasses a plugin class may have before the walk gives up.
const MAX_SUPERS: usize = 16;
/// Packages the parent class path supplies and the pinned code runs on. A mod's copy of any class
/// here counts, since it may be one a used class uses. Decaf runs the parent's, Knot the mod's.
const LIBRARIES: [&str; 7] = [
    "it/unimi/dsi/fastutil/",
    "com/google/common/",
    "com/llamalad7/mixinextras/",
    "org/spongepowered/asm/",
    "org/objectweb/asm/",
    "com/mojang/",
    "net/minecraft/",
];
/// Packages whose parent copies are Decaf's shims: never the bytes real Fabric runs.
const SHIMS: [&str; 3] = ["net/minecraft/", "com/mojang/", "net/fabricmc/"];

/// One set of Mixins (or one config plugin) proven together, with what the proof needs.
#[derive(Debug, Default, Clone)]
pub struct PinGroup {
    pub name: String,
    /// `(target, mixin)` this group proves.
    pub recognise: Vec<(String, String)>,
    /// `(target, mixin)` that must also be selected.
    pub with: Vec<(String, String)>,
    /// An optional `(target, mixin)` whose initializer writes only its own arrays.
    pub array_cache: Option<(String, String)>,
    /// The config plugin this group proves, if any.
    pub plugin: Option<String>,
    /// Class → SHA-256 of its file.
    pub classes: BTreeMap<String, [u8; 32]>,
    /// A text every pinned and private name contains, for a quick look at a class file.
    pub token: String,
    /// Names (or prefixes of names) only the group's own classes may use.
    pub private: Vec<String>,
    /// Other classes that use them and were read, with their SHA-256.
    pub readers: BTreeMap<String, [u8; 32]>,
    /// `(owner, name)` of game methods and fields no selected Mixin may change.
    pub keep_methods: Vec<(String, String)>,
    pub keep_fields: Vec<(String, String)>,
    pub absent: Vec<String>,
    /// Refmap → SHA-256 of one that maps nothing for this group's Mixins.
    pub refmaps: BTreeMap<String, [u8; 32]>,
}

/// The pinned groups. See the module docs.
#[derive(Debug, Default, Clone)]
pub struct GraphPins {
    pub groups: Vec<PinGroup>,
}

pub(crate) fn digest(hex: &str) -> Option<[u8; 32]> {
    let mut out = [0; 32];
    if hex.len() != 64 {
        return None;
    }
    for (byte, pair) in out.iter_mut().zip(hex.as_bytes().as_chunks::<2>().0) {
        *byte = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
    }
    Some(out)
}

impl GraphPins {
    /// The committed table.
    pub fn committed() -> &'static Self {
        static PINS: OnceLock<GraphPins> = OnceLock::new();
        // A table that does not parse proves nothing (`the_committed_table_parses`).
        PINS.get_or_init(|| Self::parse(TABLE).unwrap_or_default())
    }

    /// `kind \t fields...` per line; `#` starts a comment, `group` opens a group. `None` on any
    /// line this does not know: a proof with a condition dropped would be a wrong proof.
    pub fn parse(table: &str) -> Option<Self> {
        let mut groups: Vec<PinGroup> = Vec::new();
        for line in table.lines() {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let row: Vec<&str> = line.split('\t').collect();
            if let ["group", name] = row[..] {
                groups.push(PinGroup {
                    name: name.to_owned(),
                    ..Default::default()
                });
                continue;
            }
            let group = groups.last_mut()?;
            let pair = |a: &str, b: &str| (a.to_owned(), b.to_owned());
            match row[..] {
                ["recognise", target, mixin] => group.recognise.push(pair(target, mixin)),
                ["with", target, mixin] => group.with.push(pair(target, mixin)),
                ["array-cache", target, mixin] if group.array_cache.is_none() => {
                    group.array_cache = Some(pair(target, mixin));
                }
                ["plugin", class] => group.plugin = Some(class.to_owned()),
                ["class", class, hash] => {
                    group.classes.insert(class.to_owned(), digest(hash)?);
                }
                ["token", token] => group.token = token.to_owned(),
                ["private", name] => group.private.push(name.to_owned()),
                ["reader", class, hash] => {
                    group.readers.insert(class.to_owned(), digest(hash)?);
                }
                ["keep-method", owner, name] => group.keep_methods.push(pair(owner, name)),
                ["keep-field", owner, name] => group.keep_fields.push(pair(owner, name)),
                ["absent", class] => group.absent.push(class.to_owned()),
                ["refmap", name, hash] => {
                    group.refmaps.insert(name.to_owned(), digest(hash)?);
                }
                _ => return None,
            }
        }
        // What it proves must itself be pinned, and the quick look must see every name. No scan
        // looks for a plugin's classes, which may come from a library its mod nests.
        let sound = groups.iter().all(|g| {
            let scanned = !g.recognise.is_empty() || g.array_cache.is_some();
            !g.token.is_empty()
                && !g.token.contains(['/', '.'])
                && g.recognise
                    .iter()
                    .chain(&g.with)
                    .chain(&g.array_cache)
                    .map(|(_, m)| m)
                    .chain(&g.plugin)
                    .all(|c| g.classes.contains_key(c))
                && g.classes
                    .keys()
                    .filter(|_| scanned)
                    .chain(&g.private)
                    .chain(&g.plugin)
                    .all(|n| n.contains(&g.token))
        });
        sound.then_some(Self { groups })
    }
}

/// Whether `haystack` holds `needle` (Horspool). A launch's class files are some 500 MB, and a
/// naive search over them takes longer than the rest of the gate.
pub(crate) fn holds(haystack: &[u8], needle: &[u8]) -> bool {
    let Some(last) = needle.len().checked_sub(1) else {
        return true;
    };
    let mut skip = [needle.len(); 256];
    for (i, &b) in needle[..last].iter().enumerate() {
        skip[usize::from(b)] = last - i;
    }
    let mut at = 0;
    while let Some(window) = haystack.get(at..at + needle.len()) {
        if window == needle {
            return true;
        }
        at += skip[usize::from(window[last])];
    }
    false
}

/// Which classes of the launch's jars name a group's private types, or target a pinned class.
#[derive(Debug, Clone, Default)]
pub struct NameScan {
    groups: Vec<PinGroup>,
    /// Group → class → why it breaks the group's proof, for classes other than the group's own.
    outsiders: BTreeMap<String, BTreeMap<String, String>>,
    /// Classes of [`LIBRARIES`] that a mod's jar holds.
    libraries: BTreeSet<String>,
    /// Unpinned classes whose name holds a group's token, by content: `None` when two jars differ.
    own: BTreeMap<String, Option<[u8; 32]>>,
    unread: Option<String>,
}

impl NameScan {
    /// A scan for the groups with a Mixin in `selection`, or `None` when it selects none of them:
    /// the scan reads every class of the launch, so a pack without these mods skips it. A plugin
    /// group needs no scan.
    pub fn wanted(pins: &GraphPins, selection: &Selection) -> Option<Self> {
        let mut groups: Vec<PinGroup> = pins
            .groups
            .iter()
            .filter(|g| {
                g.recognise
                    .iter()
                    .any(|(target, mixin)| selected(selection, target, mixin))
            })
            .cloned()
            .collect();
        // Lithium's Block cache also runs Mth.<clinit>, even without FerriteCore.
        let block_cache = selected(selection, crate::runtime::BLOCK_CLASS, LITHIUM_BLOCK);
        let caches = pins
            .groups
            .iter()
            .filter(|g| {
                g.array_cache.as_ref().is_some_and(|(target, mixin)| {
                    selected(selection, target, mixin)
                        && (block_cache
                            || groups.iter().any(|proof| {
                                proof.keep_fields.iter().any(|(owner, _)| owner == target)
                            }))
                })
            })
            .cloned()
            .collect::<Vec<_>>();
        groups.extend(caches);
        (!groups.is_empty()).then_some(Self {
            groups,
            ..Default::default()
        })
    }

    /// One `.class` entry of a jar, by its entry name.
    pub fn add(&mut self, entry: &str, bytes: &[u8]) {
        let class = entry.strip_suffix(".class").unwrap_or(entry);
        // A multi-release jar's class replaces the one it is a version of.
        let loaded = class
            .strip_prefix("META-INF/versions/")
            .and_then(|rest| rest.split_once('/'))
            .map_or(class, |(_, name)| name);
        if LIBRARIES.iter().any(|l| loaded.starts_with(l)) {
            self.libraries.insert(loaded.to_owned());
        }
        if self
            .groups
            .iter()
            .any(|g| loaded.contains(&g.token) && !g.classes.contains_key(loaded))
        {
            self.note_own(loaded.to_owned(), Some(sha256(bytes)));
        }
        for group in &self.groups {
            if !holds(bytes, group.token.as_bytes()) || group.classes.contains_key(class) {
                continue;
            }
            // Constant pool texts are stored as they are, so a name is in the pool if and only
            // if its bytes are in the file (a hit elsewhere in the file only counts).
            let names = |name: &str| {
                holds(bytes, name.as_bytes()) || holds(bytes, name.replace('/', ".").as_bytes())
            };
            let why = if let Some(name) = group.private.iter().find(|n| names(n)) {
                format!("names {name}")
            } else if holds(bytes, MIXIN.as_bytes())
                && let Some(name) = group.classes.keys().find(|n| names(n))
            {
                format!("is a mixin that names {name}")
            } else {
                continue;
            };
            self.outsiders
                .entry(group.name.clone())
                .or_default()
                .insert(class.to_owned(), why);
        }
    }

    fn note_own(&mut self, class: String, digest: Option<[u8; 32]>) {
        self.own
            .entry(class)
            .and_modify(|seen| {
                if *seen != digest {
                    *seen = None;
                }
            })
            .or_insert(digest);
    }

    /// A jar, or an entry of one, that could not be read.
    pub fn fail(&mut self, why: String) {
        self.unread.get_or_insert(why);
    }

    /// Join another worker's part of the scan.
    pub fn merge(&mut self, other: NameScan) {
        for (group, classes) in other.outsiders {
            self.outsiders.entry(group).or_default().extend(classes);
        }
        self.libraries.extend(other.libraries);
        for (class, digest) in other.own {
            self.note_own(class, digest);
        }
        if let Some(why) = other.unread {
            self.fail(why);
        }
    }
}

/// The class file a launch loads for a name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Supplied {
    /// From the mods' own jars.
    Mod(Vec<u8>),
    /// From the parent class path: a library, or one of Decaf's shims.
    Parent(Vec<u8>),
    /// Original behind its pinned parent shim. Only the block model
    /// may inspect it. Other proofs still require a shared definition.
    BlockShim(Vec<u8>),
    /// Something supplies it, but which bytes real Fabric runs is not known (why).
    Unknown(String),
}

impl Supplied {
    fn file(&self) -> Option<&[u8]> {
        match self {
            Self::Mod(bytes) | Self::Parent(bytes) => Some(bytes),
            Self::Unknown(_) | Self::BlockShim(_) => None,
        }
    }
}

/// What a launch knows, for [`Selection::judge_graph`].
pub struct GraphEvidence<'a> {
    /// Every config Mixin holds, `parent` and late ones included, as Mixin prepared it: the plugin
    /// it runs, and a refmap only if it maps names, whoever named it. `None` for one not known.
    pub configs: &'a [Option<MixinConfig>],
    /// Config → SHA-256 of the refmap Mixin's own mapper read for it, when that is all it maps by.
    pub refmaps: &'a BTreeMap<String, [u8; 32]>,
    /// The class both real Fabric and this launch load for an internal name; `None` only when
    /// nothing supplies it.
    pub bytes: &'a dyn Fn(&str) -> Option<Supplied>,
    /// Whether real Mixin applies `mixin` to `target` for sure (M1): the selection also lists a
    /// Mixin whose plugin's decision is not known, which the real game may leave out.
    pub certain: &'a dyn Fn(&str, &str) -> bool,
    /// The scan [`NameScan::wanted`] asked for, after every class of every jar.
    pub names: Option<&'a NameScan>,
}

/// What a selection's graph Mixins were proven to be. Empty until [`Selection::judge_graph`].
#[derive(Debug, Default, PartialEq, Eq)]
pub struct GraphVerdicts {
    /// `(target, mixin)` that leave every graph answer as it was.
    pub(crate) proven: BTreeSet<(String, String)>,
    /// Selected Mixins whose config plugin edits no class.
    pub(crate) harmless: BTreeSet<String>,
    /// Independently audited static initializers, including their helper classes.
    pub(crate) array_caches: BTreeSet<(String, String)>,
    /// The configs these were judged by ([`StdHost::note_graph_configs`]).
    pub(crate) configs: Vec<Option<MixinConfig>>,
}

fn selected(selection: &Selection, target: &str, mixin: &str) -> bool {
    selection
        .on(target)
        .iter()
        .any(|m| m.summary.mixin == mixin)
}

/// Whether a selected Mixin leaves a static method of its target, or a static field the target
/// stores once in `<clinit>`, as vanilla has it. Stricter than `game_mixin_gate`'s gates, which
/// answer for a field only with its dataflow pinned. `pinned` says that the Mixin's exact code was
/// read and never names the field.
fn keeps(m: &SelectedMixin, name: &str, field: bool, pinned: bool) -> bool {
    let s = &m.summary;
    s.opaque.is_none()
        && !(field && s.mutable.iter().any(|(n, _)| n == name))
        && s.members.iter().all(|member| {
            let selects = |wanted: &str| member.selectors.iter().any(|s| s.may_select(wanted));
            // A field read could be an array read, which is as good as a write.
            let touches = field
                && !pinned
                && member.walked.read().map_or(true, |effects| {
                    effects
                        .reads
                        .iter()
                        .chain(&effects.writes)
                        .any(|f| f.name == name)
                });
            let returns = pinned || member.walked.read().is_ok_and(|effects| !effects.stops);
            match &member.role {
                Role::Shadow => true,
                Role::Accessor => !(field && selects(name)),
                Role::Invoker => true,
                // Code of the Mixin's own merged into `<clinit>`.
                Role::StaticInitializer => !touches && (!field || returns),
                Role::Injector(kind) if field && selects("<clinit>") => {
                    // <clinit> has no arguments. Extra parameters can expose a local
                    // alias of the array without a field reference in this handler.
                    plain_inject(member, kind)
                        && returns
                        && member.descriptor
                            == "(Lorg/spongepowered/asm/mixin/injection/callback/CallbackInfo;)V"
                        && !touches
                        && !member.points.is_empty()
                        && member
                            .points
                            .iter()
                            .all(|p| matches!(p, Point::Return | Point::Tail))
                }
                _ => !selects(name) && !touches,
            }
        })
}

/// The classes a class file's constant pool refers to (class entries, array elements included; an
/// annotation's type is only a text). `None` when the pool cannot be read.
fn class_refs(file: &[u8]) -> Option<BTreeSet<String>> {
    let u2 = |at: usize| {
        Some(usize::from(u16::from_be_bytes(
            file.get(at..at + 2)?.try_into().ok()?,
        )))
    };
    let mut texts = BTreeMap::new();
    let mut classes = Vec::new();
    let (mut at, mut index) = (10, 1);
    while index < u2(8)? {
        let tag = *file.get(at)?;
        at += match tag {
            1 => {
                let size = u2(at + 1)?;
                texts.insert(index, file.get(at + 3..at + 3 + size)?);
                3 + size
            }
            7 => {
                classes.push(u2(at + 1)?);
                3
            }
            8 | 16 | 19 | 20 => 3,
            15 => 4,
            3 | 4 | 9..=12 | 17 | 18 => 5,
            5 | 6 => 9,
            _ => return None,
        };
        // A long or a double takes two places.
        index += if matches!(tag, 5 | 6) { 2 } else { 1 };
    }
    let mut out = BTreeSet::new();
    for class in classes {
        let name = std::str::from_utf8(texts.get(&class)?).ok()?;
        match name.trim_start_matches('[') {
            element if element.len() == name.len() => out.insert(name.to_owned()),
            element => match element.strip_prefix('L') {
                Some(object) => out.insert(object.strip_suffix(';')?.to_owned()),
                None => false,
            },
        };
    }
    Some(out)
}

/// Whether `mixin` (internal name) may be one of `config`'s, by its package; `None` for a config
/// without one, which has no Mixins.
fn may_own(config: &MixinConfig, mixin: &str) -> Option<bool> {
    let package = config.package.as_deref()?.trim_end_matches('.');
    (!package.is_empty()).then(|| {
        mixin
            .replace('/', ".")
            .strip_prefix(package)
            .is_some_and(|rest| rest.starts_with('.'))
    })
}

/// Whether `plugin`'s `method` is a bare `return`, in the first class that declares it.
fn edits_nothing(plugin: &str, method: &str, bytes: &dyn Fn(&str) -> Option<Supplied>) -> bool {
    let mut class = plugin.to_owned();
    for _ in 0..MAX_SUPERS {
        // Nothing above a JDK class declares it.
        if class.starts_with("java/") {
            return false;
        }
        let file = match bytes(&class) {
            Some(Supplied::Mod(file)) => file,
            Some(Supplied::Parent(file)) if !SHIMS.iter().any(|s| class.starts_with(s)) => file,
            _ => return false,
        };
        let Ok(file) = ClassFile::parse(&file) else {
            return false;
        };
        if file.name != class.as_str() {
            return false;
        }
        if let Some(m) = file
            .methods
            .iter()
            .find(|m| m.name == method && m.descriptor == PLUGIN_EDIT)
        {
            const PUBLIC: u16 = 0x0001;
            const STATIC: u16 = 0x0008;
            return m.access & (PUBLIC | STATIC) == PUBLIC && m.code.as_deref() == Some(&[0xb1]);
        }
        class = file.super_name.to_string();
    }
    false
}

impl Selection {
    /// Prove what can be proven about this selection's Mixins (module docs), and say why each
    /// selected Mixin the table knows is not proven.
    pub fn judge_graph(&mut self, pins: &GraphPins, evidence: &GraphEvidence<'_>) -> Vec<String> {
        let mut refused = Vec::new();
        let mixins = self.mixins();
        // Supplied class bytes precede weaving. A remapped target may appear only
        // in the launch decisions, so the name scan alone cannot certify a pin.
        let unmodified = |class: &str| self.complete(class) && self.on(class).is_empty();
        // The pinned facts every group needs, whatever it proves.
        let pinned = |group: &PinGroup| -> Result<(), String> {
            for (class, hash) in &group.classes {
                if !unmodified(class) {
                    return Err(format!("a Mixin may change pinned class {class}"));
                }
                let file = match (evidence.bytes)(class) {
                    Some(Supplied::Unknown(why)) => return Err(format!("{class}: {why}")),
                    Some(Supplied::BlockShim(_)) => return Err(format!("{class} is a shim")),
                    Some(Supplied::Mod(file) | Supplied::Parent(file)) => file,
                    None => return Err(format!("{class} is missing")),
                };
                if sha256(&file) != *hash {
                    return Err(format!("{class} is another version"));
                }
                // What it runs on besides the pinned classes.
                let refs = class_refs(&file).ok_or_else(|| format!("{class} is unreadable"))?;
                for used in refs {
                    if used.starts_with("java/")
                        || group.classes.contains_key(&used)
                        // A pinned plugin also registers commands and events; what it runs while
                        // Mixin applies does neither.
                        || (group.plugin.is_some() && SHIMS.iter().any(|s| used.starts_with(s)))
                    {
                        continue;
                    }
                    match (evidence.bytes)(&used) {
                        None | Some(Supplied::Parent(_)) => {}
                        // The mod's own class, read with it and left unpinned (the tool's `stop`):
                        // the only one of its name.
                        Some(Supplied::Mod(_)) if used.contains(&group.token) => {
                            if evidence
                                .names
                                .is_some_and(|names| names.own.get(&used) == Some(&None))
                            {
                                return Err(format!("{class} uses {used}, which two jars supply"));
                            }
                        }
                        Some(Supplied::Mod(_) | Supplied::BlockShim(_)) => {
                            return Err(format!("{class} uses {used}, which a mod supplies"));
                        }
                        Some(Supplied::Unknown(why)) => {
                            return Err(format!("{class} uses {used}: {why}"));
                        }
                    }
                }
            }
            for class in &group.absent {
                match (evidence.bytes)(class) {
                    Some(Supplied::Unknown(why)) => return Err(format!("{class}: {why}")),
                    Some(_) => return Err(format!("{class} is present")),
                    None if mixins.contains(class) => return Err(format!("{class} is present")),
                    None => {}
                }
            }
            Ok(())
        };

        // Config plugins. One verdict per plugin class; the answer is the same for all its Mixins.
        let mut plugins: BTreeMap<&str, bool> = BTreeMap::new();
        let mut harmless = BTreeSet::new();
        let mut remapped: BTreeMap<String, Vec<&MixinConfig>> = BTreeMap::new();
        let configs: Option<Vec<&MixinConfig>> =
            evidence.configs.iter().map(Option::as_ref).collect();
        for mixin in &mixins {
            // Without every config, one of the unread ones could govern any Mixin.
            let Some(configs) = &configs else { break };
            let mut governed = false;
            let mut kept = true;
            for config in configs {
                // Every config that may own it (module docs, "Whose config").
                match may_own(config, mixin) {
                    Some(true) => {
                        governed = true;
                        if config.refmap.is_some() {
                            remapped.entry(mixin.to_owned()).or_default().push(*config);
                        }
                    }
                    Some(false) => continue,
                    None => {}
                }
                if let Some(plugin) = config.plugin.as_deref() {
                    kept &= *plugins.entry(plugin).or_insert_with(|| {
                        let plugin = plugin.replace('.', "/");
                        ["preApply", "postApply"]
                            .iter()
                            .all(|m| edits_nothing(&plugin, m, evidence.bytes))
                            || pins.groups.iter().any(|g| {
                                g.plugin.as_deref() == Some(plugin.as_str())
                                    && pinned(g)
                                        .map_err(|why| refused.push(format!("{}: {why}", g.name)))
                                        .is_ok()
                            })
                    });
                }
            }
            if governed && kept {
                harmless.insert(mixin.to_owned());
            }
        }

        let mut array_caches = BTreeSet::new();
        if let Some(names) = evidence.names.filter(|n| n.unread.is_none()) {
            for cache in &names.groups {
                if let Some((target, mixin)) = &cache.array_cache
                    && self.plugin_edits_harmless(target, mixin)
                    && (evidence.certain)(target, mixin)
                    && harmless.contains(mixin)
                    && !remapped.contains_key(mixin)
                    && !names.outsiders.contains_key(&cache.name)
                    && pinned(cache).is_ok()
                {
                    array_caches.insert((target.clone(), mixin.clone()));
                }
            }
        }
        let mut proven = BTreeSet::new();
        for group in &pins.groups {
            let here: Vec<&(String, String)> = group
                .recognise
                .iter()
                .filter(|(target, mixin)| selected(self, target, mixin))
                .collect();
            if here.is_empty() {
                continue;
            }
            let judged = (|| {
                pinned(group)?;
                for (target, mixin) in &group.with {
                    if !selected(self, target, mixin) || !(evidence.certain)(target, mixin) {
                        return Err(format!("{mixin} is not surely selected on {target}"));
                    }
                }
                for (target, mixin) in here.iter().copied().chain(&group.with) {
                    // A pin on this class does not cover inherited edits, or a
                    // plugin discovered only in the runtime's config index.
                    if self.is_opaque(target, mixin) {
                        return Err(format!("{mixin} is opaque on {target}"));
                    }
                    if !harmless.contains(mixin) {
                        return Err(format!("the config plugin of {mixin} may edit its target"));
                    }
                    let unread = |config: &&MixinConfig| {
                        let name = config.refmap.as_deref().unwrap_or_default();
                        let read = evidence.refmaps.get(&config.path);
                        read.is_none() || group.refmaps.get(name) != read
                    };
                    if remapped
                        .get(mixin)
                        .is_some_and(|configs| configs.iter().any(unread))
                    {
                        return Err(format!("the config of {mixin} names a refmap"));
                    }
                }
                let names = evidence
                    .names
                    .ok_or("the launch's classes were not scanned")?;
                if let Some(why) = &names.unread {
                    return Err(why.clone());
                }
                if !names.groups.iter().any(|g| g.name == group.name) {
                    return Err("the scan did not look for its names".to_owned());
                }
                for class in &names.libraries {
                    if let Some(Supplied::Unknown(why)) = (evidence.bytes)(class) {
                        return Err(format!("{class}: {why}"));
                    }
                }
                for (class, why) in names.outsiders.get(&group.name).into_iter().flatten() {
                    let read = unmodified(class)
                        && group.readers.get(class).is_some_and(|hash| {
                            (evidence.bytes)(class)
                                .is_some_and(|b| b.file().is_some_and(|b| sha256(b) == *hash))
                        });
                    if !read {
                        return Err(format!("{class} {why}"));
                    }
                }
                for (keep, field) in [(&group.keep_methods, false), (&group.keep_fields, true)] {
                    for (owner, name) in keep {
                        if !self.complete(owner) {
                            return Err(format!("incomplete Mixin selection for {owner}.{name}"));
                        }
                        for m in self.on(owner) {
                            let mixin = &m.summary.mixin;
                            if !harmless.contains(mixin) || remapped.contains_key(mixin) {
                                return Err(format!(
                                    "the config of {mixin} may change {owner}.{name}"
                                ));
                            }
                            let pinned = field
                                && array_caches.iter().any(|(t, c)| t == owner && c == mixin)
                                && evidence.names.is_some_and(|names| {
                                    names.groups.iter().any(|g| {
                                        g.array_cache.as_ref().is_some_and(|(_, c)| c == mixin)
                                            && g.classes.keys().all(|class| {
                                                (evidence.bytes)(class).is_some_and(|b| {
                                                    b.file().is_some_and(|b| {
                                                        !b.windows(name.len())
                                                            .any(|text| text == name.as_bytes())
                                                    })
                                                })
                                            })
                                    })
                                });
                            if !keeps(m, name, field, pinned) {
                                return Err(format!("{mixin} may change {owner}.{name}"));
                            }
                        }
                    }
                }
                Ok(())
            })();
            match judged {
                Ok(()) => proven.extend(here.into_iter().cloned()),
                Err(why) => refused.push(format!("{}: {why}", group.name)),
            }
        }
        self.mark_uncertain(evidence.certain);
        // A refmap gives a selector, an accessor's name or an instruction's target another
        // meaning than the annotation spells (`ReferenceMapper.remapWithContext`), so what the
        // summary says of such a Mixin is about other members. The evidence does not say which
        // Mixins a refmap has rows for. A config with `"parent"` may inherit a refmap from it.
        self.replace_mixins(|target, m| {
            let mixin = &m.summary.mixin;
            let maps = evidence.configs.iter().any(|config| match config {
                Some(config) => {
                    (config.refmap.is_some() || config.parent.is_some())
                        && may_own(config, mixin) != Some(false)
                }
                None => true,
            });
            let read = || proven.iter().any(|(t, m)| t == target && m == mixin);
            // One that has only a constructor that stores nothing has no name to map.
            let names = m.summary.opaque.is_some()
                || !m.summary.interfaces.is_empty()
                || !m.summary.members.iter().all(|member| {
                    member.role == Role::Initializer
                        && bounded(member).is_some_and(|effects| effects.writes.is_empty())
                });
            (maps && names && !read())
                .then(|| Arc::new(m.opaque("its config's refmap maps names".to_owned())))
        });
        self.graph = GraphVerdicts {
            proven,
            harmless,
            array_caches,
            configs: evidence.configs.to_vec(),
        };
        refused
    }

    /// How many `(target, mixin)` pairs on the state graph [`Self::judge_graph`] proved.
    pub fn graph_proven(&self) -> usize {
        self.graph.proven.len() - self.shapes_proven() - self.versions_proven()
    }

    /// How many pairs on the shape classes it proved.
    pub fn shapes_proven(&self) -> usize {
        let shape = |(target, _): &&(String, String)| is_shape_class(target);
        self.graph.proven.iter().filter(shape).count()
    }

    /// How many Mixins on `SharedConstants` it proved to keep the version answers.
    pub fn versions_proven(&self) -> usize {
        let version = |(target, _): &&(String, String)| target == SHARED_CONSTANTS;
        self.graph.proven.iter().filter(version).count()
    }
}

impl StdHost {
    pub(crate) fn array_cache_proven(&self, target: &str, mixin: &str) -> bool {
        matches!(self.game_mixins(), GameMixins::Selected(s)
            if s.complete(target) && s.graph.array_caches.iter().any(|(t, m)| t == target && m == mixin))
    }

    /// Whether `mixin`, woven into `target` as this launch would, is proven to leave every
    /// state-graph answer as vanilla gives it. False without a judged selection.
    pub(crate) fn graph_mixin_proven(&self, target: &str, mixin: &str) -> bool {
        matches!(self.game_mixins(), GameMixins::Selected(s)
            if s.complete(target) && s.graph.proven.iter().any(|(t, m)| t == target && m == mixin))
    }

    /// Whether `mixin`, woven into the shape class `target`, is proven to leave the shape calls
    /// `voxel_shape_gate` lists as vanilla answers them. False without a judged selection.
    pub(crate) fn shape_mixin_proven(&self, target: &str, mixin: &str) -> bool {
        is_shape_class(target) && self.graph_mixin_proven(target, mixin)
    }

    /// Whether `mixin`, woven into `SharedConstants`, is proven to leave the two answers of
    /// [`StdHost::exact_version_query`] as vanilla gives them. False without a judged selection.
    pub(crate) fn version_mixin_proven(&self, mixin: &str) -> bool {
        self.graph_mixin_proven(SHARED_CONSTANTS, mixin)
    }

    /// Whether this launch's Mixins on `target` are known and no config plugin of theirs may edit
    /// it. A Mixin can be opaque for another reason (its super-Mixin), so a plugin that provably
    /// edits nothing is enough. False without a judged selection.
    pub(crate) fn target_unedited(&self, target: &str) -> bool {
        matches!(self.game_mixins(), GameMixins::Selected(s)
        if s.complete(target)
            && s.on(target).iter().all(|m| {
                m.summary.opaque.is_none() || s.graph.harmless.contains(&m.summary.mixin)
            }))
    }

    /// Mixin's configs, read again for the report as [`GraphEvidence::configs`] was: one a mod
    /// added after the graph was judged may own a Mixin whose verdict rests on another config,
    /// so the first such difference is one counted call, like a late Mixin
    /// ([`Self::note_game_mixin_rows`]). `true` when there is one.
    pub fn note_graph_configs(&mut self, configs: &[Option<MixinConfig>]) -> bool {
        let GameMixins::Selected(selection) = self.game_mixins() else {
            return false;
        };
        let GraphVerdicts {
            harmless,
            configs: judged,
            ..
        } = &selection.graph;
        let changed = configs
            .iter()
            .filter(|c| !judged.contains(c))
            .chain(judged.iter().filter(|c| !configs.contains(c)));
        let matters = harmless.iter().any(|mixin| {
            changed.clone().any(|config| match config {
                Some(config) => may_own(config, mixin).unwrap_or(config.plugin.is_some()),
                None => true,
            })
        });
        if matters {
            self.note_late_selection();
        }
        matters
    }

    /// Whether the config plugin of the selected `mixin` provably edits none of its targets
    /// (module docs, "Config plugins"). Like the other gates: true when no selection applies
    /// (`Absent`), false while it is not known (`Pending`) and for a Mixin it does not know.
    pub(crate) fn mixin_plugin_edits_harmless(&self, mixin: &str) -> bool {
        match self.game_mixins() {
            GameMixins::Absent => true,
            GameMixins::Pending => false,
            GameMixins::Selected(s) => s.graph.harmless.contains(mixin),
        }
    }

    /// Whether `mixin`'s bytes name what Mixin looks for: every config is known, one of them owns
    /// it, and none that may own it maps names by a refmap. True when no selection applies
    /// (`Absent`), false while it is not known (`Pending`).
    pub(crate) fn mixin_unmapped(&self, mixin: &str) -> bool {
        match self.game_mixins() {
            GameMixins::Absent => true,
            GameMixins::Pending => false,
            GameMixins::Selected(s) => {
                let owns = |config: &MixinConfig| may_own(config, mixin) == Some(true);
                let configs = &s.graph.configs;
                configs.iter().flatten().any(owns)
                    && configs.iter().all(|config| {
                        config.as_ref().is_some_and(|config| {
                            !owns(config) || (config.refmap.is_none() && config.parent.is_none())
                        })
                    })
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::hotspot_api::{HostSession, Routes};
    use crate::runtime::mixin_handlers::testing::javac_release;
    use crate::runtime::voxel_shape::{ARRAY_VOXEL_SHAPE, SHAPES, VOXEL_SHAPE};
    use crate::runtime::{LaunchMixinDecisions, MethodRef, NativeJar, Value};
    use std::sync::Arc;

    const STATE: &str = "net/minecraft/world/level/block/state/";
    const HOLDER: &str = "net/minecraft/world/level/block/state/StateHolder";
    const DEFINITION: &str = "net/minecraft/world/level/block/state/StateDefinition";
    const BUILDER: &str = "net/minecraft/world/level/block/state/StateDefinition$Builder";
    const PROPERTY: &str = "net/minecraft/world/level/block/state/properties/Property";
    const MTH: &str = "net/minecraft/util/Mth";
    const UTIL: &str = "net/minecraft/util/Util";

    /// ferritecore's shape in small: two Mixins that rewrite the methods the graph is built by, a
    /// helper both use, a config plugin whose empty bodies are inherited, and classes of other
    /// mods that do or do not touch them. Everything under `net/` and `org/` stays out of the jar.
    const SOURCES: &[(&str, &str)] = &[
        (
            "org/spongepowered/asm/mixin/Unique.java",
            "package org.spongepowered.asm.mixin; @java.lang.annotation.Retention(java.lang.annotation.RetentionPolicy.RUNTIME) public @interface Unique {}",
        ),
        (
            "net/minecraft/world/level/block/state/StateHolder.java",
            "package net.minecraft.world.level.block.state; public abstract class StateHolder { protected final Object owner = null; void initializeNeighbors(Object[][] n) {} public Object setValue(Object p, Object v) { return null; } }",
        ),
        (
            "net/minecraft/world/level/block/state/BlockBehaviour.java",
            "package net.minecraft.world.level.block.state; public abstract class BlockBehaviour { public static abstract class BlockStateBase extends StateHolder { private boolean isRandomlyTicking; } }",
        ),
        (
            "net/minecraft/world/level/block/state/StateDefinition.java",
            "package net.minecraft.world.level.block.state; public class StateDefinition { public static class Builder { public Builder add(Object... p) { return this; } } }",
        ),
        (
            "net/minecraft/util/Mth.java",
            "package net.minecraft.util; public class Mth { public static float[] SIN; private static final int[] BITS = {1}; public static boolean isPowerOfTwo(int i) { return false; } }",
        ),
        (
            "org/objectweb/asm/tree/ClassNode.java",
            "package org.objectweb.asm.tree; public class ClassNode { public int access; public java.util.List<Object> visibleAnnotations; }",
        ),
        (
            "org/spongepowered/asm/mixin/extensibility/IMixinInfo.java",
            "package org.spongepowered.asm.mixin.extensibility; public interface IMixinInfo {}",
        ),
        (
            "fast/Table.java",
            "package fast; public class Table { public static Object fast_next(Object o) { return o; } }",
        ),
        (
            "fast/HolderMixin.java",
            "package fast; import net.minecraft.world.level.block.state.StateHolder; @org.spongepowered.asm.mixin.Mixin(StateHolder.class) public abstract class HolderMixin { void initializeNeighbors(Object[][] n) { Table.fast_next(n); } }",
        ),
        (
            "fast/DefinitionMixin.java",
            "package fast; import org.spongepowered.asm.mixin.injection.*; import org.spongepowered.asm.mixin.injection.callback.CallbackInfo; import net.minecraft.world.level.block.state.StateDefinition; @org.spongepowered.asm.mixin.Mixin(StateDefinition.class) public abstract class DefinitionMixin { @Inject(method = \"createMultiPropertyStates\", at = @At(\"HEAD\")) private void fast(CallbackInfo ci) { Table.fast_next(ci); } }",
        ),
        (
            "fast/BasePlugin.java",
            "package fast; import org.objectweb.asm.tree.ClassNode; import org.spongepowered.asm.mixin.extensibility.IMixinInfo; public class BasePlugin { public void preApply(String t, ClassNode c, String m, IMixinInfo i) {} public void postApply(String t, ClassNode c, String m, IMixinInfo i) {} }",
        ),
        (
            "fast/Plugin.java",
            "package fast; public class Plugin extends BasePlugin { public boolean shouldApplyMixin(String t, String m) { return true; } }",
        ),
        (
            "fast/EditingPlugin.java",
            "package fast; import org.objectweb.asm.tree.ClassNode; import org.spongepowered.asm.mixin.extensibility.IMixinInfo; public class EditingPlugin extends BasePlugin { public void postApply(String t, ClassNode c, String m, IMixinInfo i) { c.access = 1; } }",
        ),
        (
            "fast/PreEditingPlugin.java",
            "package fast; import org.objectweb.asm.tree.ClassNode; import org.spongepowered.asm.mixin.extensibility.IMixinInfo; public class PreEditingPlugin extends BasePlugin { public void preApply(String t, ClassNode c, String m, IMixinInfo i) { c.access = 1; } }",
        ),
        // MoreCulling's shape: a plugin whose bodies come from a library of another name, which
        // hands the node to a helper that takes an annotation off it.
        (
            "cull/Plugin.java",
            "package cull; public class Plugin extends restrict.BasePlugin {}",
        ),
        (
            "restrict/BasePlugin.java",
            "package restrict; import org.objectweb.asm.tree.ClassNode; import org.spongepowered.asm.mixin.extensibility.IMixinInfo; public class BasePlugin { private final Cleaner cleaner = new Cleaner(); public void preApply(String t, ClassNode c, String m, IMixinInfo i) {} public void postApply(String t, ClassNode c, String m, IMixinInfo i) { cleaner.clean(c); } }",
        ),
        (
            "restrict/Cleaner.java",
            "package restrict; public class Cleaner { void clean(org.objectweb.asm.tree.ClassNode c) { if (c.visibleAnnotations != null) c.visibleAnnotations.remove(this); } }",
        ),
        // Code that runs on a library class, through an array of another, and on an unpinned class
        // of its own mod.
        (
            "com/google/common/Lib.java",
            "package com.google.common; public class Lib extends Base { public static Object make() { return null; } }",
        ),
        (
            "com/google/common/Base.java",
            "package com.google.common; public class Base {}",
        ),
        (
            "elsewhere/Dep.java",
            "package elsewhere; public class Dep {}",
        ),
        (
            "fast/Options.java",
            "package fast; public class Options { static int level = 1; }",
        ),
        (
            "fast/Uses.java",
            "package fast; public class Uses { long wide = 1L << 40; double real = 0.1; Object a = com.google.common.Lib.make(); Object b = new elsewhere.Dep[0][0]; int c = Options.level; }",
        ),
        // modernfix's shape: one standalone Mixin on StateDefinition, valid alone or with fast.
        (
            "solo/SoloMixin.java",
            "package solo; import org.spongepowered.asm.mixin.injection.*; import org.spongepowered.asm.mixin.injection.callback.CallbackInfo; import net.minecraft.world.level.block.state.StateDefinition; @org.spongepowered.asm.mixin.Mixin(StateDefinition.class) public abstract class SoloMixin { @Inject(method = \"createMultiPropertyStates\", at = @At(\"HEAD\")) private void solo(CallbackInfo ci) {} }",
        ),
        // modernfix's `PropertyMixin` in small: interned names, compared by identity.
        (
            "org/spongepowered/asm/mixin/Overwrite.java",
            "package org.spongepowered.asm.mixin; @java.lang.annotation.Retention(java.lang.annotation.RetentionPolicy.RUNTIME) public @interface Overwrite {}",
        ),
        (
            "org/spongepowered/asm/mixin/injection/ModifyVariable.java",
            "package org.spongepowered.asm.mixin.injection; @java.lang.annotation.Retention(java.lang.annotation.RetentionPolicy.RUNTIME) public @interface ModifyVariable { String[] method(); At at(); int ordinal() default -1; boolean argsOnly() default false; }",
        ),
        (
            "solo/PropertyMixin.java",
            "package solo; import org.spongepowered.asm.mixin.*; import org.spongepowered.asm.mixin.injection.*; @Mixin(targets = \"net.minecraft.world.level.block.state.properties.Property\") public abstract class PropertyMixin { @Shadow @Final private String name; @ModifyVariable(method = \"<init>\", at = @At(\"HEAD\"), ordinal = 0, argsOnly = true) private static String internName(String name) { return name.intern(); } @Overwrite public boolean equals(Object o) { return this == o || o instanceof PropertyMixin p && name == p.name; } }",
        ),
        (
            "other/PropertyName.java",
            "package other; @org.spongepowered.asm.mixin.Mixin(targets = \"net.minecraft.world.level.block.state.properties.Property\") public abstract class PropertyName { public String getName() { return \"other\"; } }",
        ),
        (
            "other/Unknown.java",
            "package other; import net.minecraft.world.level.block.state.StateHolder; @org.spongepowered.asm.mixin.Mixin(StateHolder.class) public abstract class Unknown { public Object setValue(Object p, Object v) { return this; } }",
        ),
        (
            "other/Idle.java",
            "package other; @org.spongepowered.asm.mixin.Mixin(net.minecraft.world.level.block.state.StateDefinition.class) public abstract class Idle {}",
        ),
        (
            "other/ReflectingState.java",
            "package other; @org.spongepowered.asm.mixin.Mixin(net.minecraft.world.level.block.state.StateHolder.class) public abstract class ReflectingState { void initializeNeighbors(Object[][] n) throws Exception { Class.forName(\"java.lang.Object\"); } }",
        ),
        (
            "other/IdleHolder.java",
            "package other; @org.spongepowered.asm.mixin.Mixin(net.minecraft.world.level.block.state.StateHolder.class) public abstract class IdleHolder {}",
        ),
        // ferritecore's shape: an equivalent method that reaches reflection.
        (
            "solo/ReflectingHolder.java",
            "package solo; @org.spongepowered.asm.mixin.Mixin(net.minecraft.world.level.block.state.StateHolder.class) public abstract class ReflectingHolder { void initializeNeighbors(Object[][] n) throws Exception { Class.forName(\"java.lang.Object\"); } }",
        ),
        (
            "other/fast/HolderAccess.java",
            "package other.fast; @org.spongepowered.asm.mixin.Mixin(net.minecraft.world.level.block.state.StateHolder.class) public interface HolderAccess {}",
        ),
        // Kiwi's shape: injects into StateDefinition$Builder to add properties when opted in.
        (
            "other/KiwiBuilderMixin.java",
            "package other; import org.spongepowered.asm.mixin.injection.*; import org.spongepowered.asm.mixin.injection.callback.CallbackInfo; import net.minecraft.world.level.block.state.StateDefinition; @org.spongepowered.asm.mixin.Mixin(StateDefinition.Builder.class) public abstract class KiwiBuilderMixin { @Inject(method = \"add\", at = @At(\"HEAD\")) private void inject(CallbackInfo ci) {} }",
        ),
        (
            "other/OnProperty.java",
            "package other; @org.spongepowered.asm.mixin.Mixin(targets = \"net.minecraft.world.level.block.state.properties.Property\") public abstract class OnProperty {}",
        ),
        (
            "other/Names.java",
            "package other; public class Names { Object go(Object o) { return fast.Table.fast_next(o); } }",
        ),
        (
            "other/Reflects.java",
            "package other; public class Reflects { Object go() throws Exception { return Class.forName(\"fast.Table\"); } }",
        ),
        (
            "other/OnPinned.java",
            "package other; @org.spongepowered.asm.mixin.Mixin(targets = \"fast.HolderMixin\") public class OnPinned {}",
        ),
        (
            "other/Bystander.java",
            "package other; public class Bystander { String fastest = \"fast\"; }",
        ),
        // lithium's shape: replaces the sine table after `<clinit>` and two unrelated methods.
        (
            "other/SineMixin.java",
            "package other; import org.spongepowered.asm.mixin.*; import org.spongepowered.asm.mixin.injection.*; import org.spongepowered.asm.mixin.injection.callback.CallbackInfo; @Mixin(net.minecraft.util.Mth.class) public class SineMixin { @Shadow @Final @Mutable public static float[] SIN; @Inject(method = \"<clinit>\", at = @At(\"RETURN\")) private static void init(CallbackInfo ci) { SIN = null; } public static float sin(double d) { return 0; } }",
        ),
        (
            "other/PowerMixin.java",
            "package other; @org.spongepowered.asm.mixin.Mixin(net.minecraft.util.Mth.class) public class PowerMixin { public static boolean isPowerOfTwo(int i) { return true; } }",
        ),
        (
            "other/BitsMixin.java",
            "package other; import org.spongepowered.asm.mixin.*; import org.spongepowered.asm.mixin.injection.*; import org.spongepowered.asm.mixin.injection.callback.CallbackInfo; @Mixin(net.minecraft.util.Mth.class) public class BitsMixin { @Shadow @Final private static int[] BITS; @Inject(method = \"sin\", at = @At(\"HEAD\")) private static void init(CallbackInfo ci) { BITS[0] = 2; } }",
        ),
        (
            "other/ClinitMixin.java",
            "package other; import org.spongepowered.asm.mixin.*; import org.spongepowered.asm.mixin.injection.*; import org.spongepowered.asm.mixin.injection.callback.CallbackInfo; @Mixin(net.minecraft.util.Mth.class) public class ClinitMixin { @Inject(method = \"<clinit>\", at = @At(\"HEAD\"), cancellable = true) private static void init(CallbackInfo ci) {} }",
        ),
        (
            "com/llamalad7/mixinextras/sugar/Local.java",
            "package com.llamalad7.mixinextras.sugar; public @interface Local {}",
        ),
        (
            "other/LocalArrayMixin.java",
            "package other; import org.spongepowered.asm.mixin.*; import org.spongepowered.asm.mixin.injection.*; import org.spongepowered.asm.mixin.injection.callback.CallbackInfo; @Mixin(net.minecraft.util.Mth.class) public class LocalArrayMixin { @Inject(method = \"<clinit>\", at = @At(\"RETURN\")) private static void init(CallbackInfo ci, @com.llamalad7.mixinextras.sugar.Local int[] a) { java.util.Arrays.fill(a, 0); } }",
        ),
        (
            "other/ArrayStoreMixin.java",
            "package other; import org.spongepowered.asm.mixin.*; import org.spongepowered.asm.mixin.injection.*; import org.spongepowered.asm.mixin.injection.callback.CallbackInfo; @Mixin(net.minecraft.util.Mth.class) public class ArrayStoreMixin { private static int[] alias; @Inject(method = \"<clinit>\", at = @At(\"TAIL\")) private static void init(CallbackInfo ci) { if (alias != null) alias[0] = 2; } }",
        ),
        (
            "other/CacheMixin.java",
            "package other; import org.spongepowered.asm.mixin.*; import org.spongepowered.asm.mixin.injection.*; import org.spongepowered.asm.mixin.injection.callback.CallbackInfo; @Mixin(net.minecraft.util.Mth.class) public class CacheMixin { @Inject(method = \"<clinit>\", at = @At(\"RETURN\")) private static void init(CallbackInfo ci) { Cache.init(); } }",
        ),
        (
            "other/Cache.java",
            "package other; public class Cache { private static final int[] table = {1}; public static void init() {} }",
        ),
        (
            "other/CacheOfBits.java",
            "package other; public class CacheOfBits { private static final int[] BITS = {1}; public static void init() {} }",
        ),
        (
            "other/OnCache.java",
            "package other; @org.spongepowered.asm.mixin.Mixin(targets = \"other.Cache\") public class OnCache {}",
        ),
        // Fabric API's `content/registry/BlockBehaviourBlockStateBaseMixin` shape: platform-package
        // Mixin refreshing `isRandomlyTicking` (non-graph cache) vs mutating `owner` (graph field).
        (
            "net/fabricmc/fabric/mixin/content/StateTickMixin.java",
            "package net.fabricmc.fabric.mixin.content; import org.spongepowered.asm.mixin.*; import net.minecraft.world.level.block.state.BlockBehaviour; @Mixin(BlockBehaviour.BlockStateBase.class) public abstract class StateTickMixin { @Shadow private boolean isRandomlyTicking; public void refresh() { this.isRandomlyTicking = true; } }",
        ),
        (
            "net/fabricmc/fabric/mixin/content/StateOwnerMixin.java",
            "package net.fabricmc.fabric.mixin.content; import org.spongepowered.asm.mixin.*; import net.minecraft.world.level.block.state.BlockBehaviour; @Mixin(BlockBehaviour.BlockStateBase.class) public abstract class StateOwnerMixin { @Shadow protected Object owner; public void clobber(Object o) { this.owner = o; } }",
        ),
        // Lithium's `BlockStateBaseMixin` shape: own added fields initialized to constants in `<init>`
        // vs mutating a `@Shadow` field or calling code in `<init>`.
        (
            "other/OwnInitMixin.java",
            "package other; import org.spongepowered.asm.mixin.*; import net.minecraft.world.level.block.state.BlockBehaviour; @Mixin(BlockBehaviour.BlockStateBase.class) public abstract class OwnInitMixin { @Unique private int flags = -1; @Unique private Object cache = null; }",
        ),
        (
            "other/NonUniqueInitMixin.java",
            "package other; import org.spongepowered.asm.mixin.*; import net.minecraft.world.level.block.state.BlockBehaviour; @Mixin(BlockBehaviour.BlockStateBase.class) public abstract class NonUniqueInitMixin { private int flags = -1; private Object cache = null; }",
        ),
        (
            "other/ShadowInitMixin.java",
            "package other; import org.spongepowered.asm.mixin.*; import net.minecraft.world.level.block.state.BlockBehaviour; @Mixin(BlockBehaviour.BlockStateBase.class) public abstract class ShadowInitMixin { @Shadow protected Object owner; public ShadowInitMixin() { this.owner = null; } }",
        ),
        (
            "other/CallInitMixin.java",
            "package other; import org.spongepowered.asm.mixin.*; import net.minecraft.world.level.block.state.BlockBehaviour; @Mixin(BlockBehaviour.BlockStateBase.class) public abstract class CallInitMixin { private Object box = new Object(); }",
        ),
        // c2me/lithium's `BlockMixin` shape: own added static cache in `<clinit>` on `Block` vs
        // writing a target static field or adding `<clinit>` on a graph class.
        (
            "net/minecraft/world/level/block/Block.java",
            "package net.minecraft.world.level.block; public class Block { public static int GAME_STATIC; }",
        ),
        (
            "other/BlockStaticCacheMixin.java",
            "package other; import org.spongepowered.asm.mixin.*; import net.minecraft.world.level.block.Block; @Mixin(Block.class) public abstract class BlockStaticCacheMixin { @Unique private static int cache = 512; }",
        ),
        (
            "other/BlockStaticAllocationMixin.java",
            "package other; import org.spongepowered.asm.mixin.*; import net.minecraft.world.level.block.Block; @Mixin(Block.class) public abstract class BlockStaticAllocationMixin { @Unique private static final Object CACHE = new Object(); }",
        ),
        (
            "other/BlockStaticWriteMixin.java",
            "package other; import org.spongepowered.asm.mixin.*; import net.minecraft.world.level.block.Block; @Mixin(Block.class) public abstract class BlockStaticWriteMixin { @Shadow public static int GAME_STATIC; static { GAME_STATIC = 1; } }",
        ),
        // lithium's `ShapesMixin` in small, and what may be selected beside it.
        (
            "fast/ShapesMixin.java",
            "package fast; @org.spongepowered.asm.mixin.Mixin(targets = \"net.minecraft.world.phys.shapes.Shapes\") public abstract class ShapesMixin { public static Object create(double a) { return Table.fast_next(null); } }",
        ),
        (
            "other/ShapesHook.java",
            "package other; @org.spongepowered.asm.mixin.Mixin(targets = \"net.minecraft.world.phys.shapes.Shapes\") public abstract class ShapesHook { public static Object box(double a) { return null; } }",
        ),
        (
            "other/ShapeAccess.java",
            "package other; @org.spongepowered.asm.mixin.Mixin(targets = \"net.minecraft.world.phys.shapes.VoxelShape\") public interface ShapeAccess {}",
        ),
        (
            "other/MakeMixin.java",
            "package other; @org.spongepowered.asm.mixin.Mixin(targets = \"net.minecraft.util.Util\") public abstract class MakeMixin { public static Object make(Object o) { return o; } }",
        ),
        (
            "other/BoxMixin.java",
            "package other; @org.spongepowered.asm.mixin.Mixin(net.minecraft.world.level.block.Block.class) public abstract class BoxMixin { public static Object box(double a) { return null; } }",
        ),
        // Distant Horizons' shape: a Mixin on `SharedConstants` that makes a logger and logs one
        // line at the end of `<clinit>`. `SetsVersion` is the same but for one call.
        (
            "net/minecraft/SharedConstants.java",
            "package net.minecraft; public class SharedConstants { public static boolean CHECK_DATA_FIXER_SCHEMA = true; public static int getProtocolVersion() { return 777; } public static void setVersion(Object v) {} }",
        ),
        (
            "demo/Log.java",
            "package demo; public class Log { public void info(String line) {} }",
        ),
        (
            "demo/LogBuilder.java",
            "package demo; public class LogBuilder { public Log build() { return new Log(); } }",
        ),
        (
            "demo/VersionMixin.java",
            "package demo; import org.spongepowered.asm.mixin.*; import org.spongepowered.asm.mixin.injection.*; import org.spongepowered.asm.mixin.injection.callback.CallbackInfo; @Mixin(net.minecraft.SharedConstants.class) public class VersionMixin { @Unique private static final Log LOG = new LogBuilder().build(); @Inject(method = \"<clinit>\", at = @At(\"TAIL\")) private static void demo$log(CallbackInfo ci) { LOG.info(\"set\"); } }",
        ),
        (
            "demo/SetsVersion.java",
            "package demo; import org.spongepowered.asm.mixin.*; import org.spongepowered.asm.mixin.injection.*; import org.spongepowered.asm.mixin.injection.callback.CallbackInfo; @Mixin(net.minecraft.SharedConstants.class) public class SetsVersion { @Unique private static final Log LOG = new LogBuilder().build(); @Inject(method = \"<clinit>\", at = @At(\"TAIL\")) private static void demo$log(CallbackInfo ci) { LOG.info(\"set\"); net.minecraft.SharedConstants.setVersion(new Object()); } }",
        ),
        // A handler that is read: it asks its callback alone.
        (
            "demo/QuietVersion.java",
            "package demo; import org.spongepowered.asm.mixin.*; import org.spongepowered.asm.mixin.injection.*; import org.spongepowered.asm.mixin.injection.callback.CallbackInfo; @Mixin(net.minecraft.SharedConstants.class) public class QuietVersion { @Inject(method = \"<clinit>\", at = @At(\"TAIL\")) private static void demo$log(CallbackInfo ci) { ci.getId(); } }",
        ),
        // The same again, but one clears a flag and one may leave `<clinit>` before it is set.
        (
            "demo/ClearsFlag.java",
            "package demo; import org.spongepowered.asm.mixin.*; import org.spongepowered.asm.mixin.injection.*; import org.spongepowered.asm.mixin.injection.callback.CallbackInfo; @Mixin(net.minecraft.SharedConstants.class) public class ClearsFlag { @Inject(method = \"<clinit>\", at = @At(\"TAIL\")) private static void demo$log(CallbackInfo ci) { ci.getId(); net.minecraft.SharedConstants.CHECK_DATA_FIXER_SCHEMA = false; } }",
        ),
        (
            "demo/SkipsFlag.java",
            "package demo; import org.spongepowered.asm.mixin.*; import org.spongepowered.asm.mixin.injection.*; import org.spongepowered.asm.mixin.injection.callback.CallbackInfo; @Mixin(net.minecraft.SharedConstants.class) public class SkipsFlag { @Inject(method = \"<clinit>\", at = @At(\"HEAD\"), cancellable = true) private static void demo$log(CallbackInfo ci) { ci.getId(); } }",
        ),
        (
            "demo/NamesLog.java",
            "package demo; @org.spongepowered.asm.mixin.Mixin(targets = \"net.minecraft.util.Util\") public class NamesLog { static void go() { new Log().info(\"a\"); } }",
        ),
        (
            "demo/Plain.java",
            "package demo; public class Plain { static void go() { new Log().info(\"a\"); } }",
        ),
        (
            "other/StateStaticCacheMixin.java",
            "package other; import org.spongepowered.asm.mixin.*; import net.minecraft.world.level.block.state.StateDefinition; @Mixin(StateDefinition.class) public abstract class StateStaticCacheMixin { private static final Object CACHE = new Object(); }",
        ),
    ];

    /// A content pin says nothing of a Mixin whose names a refmap replaces, or whose config is
    /// not known.
    #[test]
    fn a_mixin_is_unmapped_only_beside_known_configs_without_a_refmap() {
        let host = |configs: Vec<Option<MixinConfig>>| {
            let mut selection = Selection::default();
            selection.graph.configs = configs;
            let mut host = StdHost::new();
            host.install_game_mixins(GameMixins::Selected(Arc::new(selection)));
            host
        };
        let plain = || config("demo.mixin", None, None);
        let mapped = |package: &str| config(package, None, Some("demo.refmap.json"));
        for (configs, unmapped) in [
            (vec![plain()], true),
            (vec![plain(), mapped("other.mixin")], true),
            (vec![], false),
            (vec![mapped("other.mixin")], false),
            (vec![mapped("demo.mixin")], false),
            (vec![plain(), mapped("demo")], false),
            (vec![plain(), None], false),
        ] {
            let case = format!("{configs:?}");
            assert_eq!(
                host(configs).mixin_unmapped("demo/mixin/Wall"),
                unmapped,
                "{case}"
            );
        }
        assert!(StdHost::new().mixin_unmapped("demo/mixin/Wall"));
        let mut pending = StdHost::new();
        pending.install_game_mixins(GameMixins::Pending);
        assert!(!pending.mixin_unmapped("demo/mixin/Wall"));
    }

    fn hex(bytes: &[u8]) -> String {
        sha256(bytes).iter().map(|b| format!("{b:02x}")).collect()
    }

    /// One launch: its class files, its config, what Mixin selected and the pins it is judged by.
    #[derive(Clone)]
    struct Launch {
        /// The mods' classes, and the parent class path's.
        files: BTreeMap<String, Vec<u8>>,
        parent: BTreeMap<String, Vec<u8>>,
        /// Classes that are there, but not known.
        unknown: Vec<&'static str>,
        /// Jar entries behind the ones `files` answers with.
        shadowed: Vec<(&'static str, Vec<u8>)>,
        configs: Vec<Option<MixinConfig>>,
        /// What Mixin read as each config's refmap.
        refmaps: BTreeMap<String, [u8; 32]>,
        /// `(mixin, target)`
        selected: Vec<(&'static str, &'static str)>,
        pins: String,
        /// The Mixins whose plugin's decision is not known.
        uncertain: Vec<&'static str>,
        /// A target whose selection may have omitted Mixins.
        incomplete: Option<&'static str>,
        /// Mixins listed in the jar's config that the launch's plugin declined for sure.
        declined: Vec<&'static str>,
        /// Whether every class was scanned, and a jar the scan could not read.
        scanned: bool,
        unread: Option<&'static str>,
    }

    fn config(package: &str, plugin: Option<&str>, refmap: Option<&str>) -> Option<MixinConfig> {
        let json = serde_json::json!({"package": package, "plugin": plugin, "refmap": refmap});
        MixinConfig::read("x.mixins.json", json.to_string().as_bytes())
    }

    /// The pair selected as it should be, with the mods that use `fast`'s names left out; `None`
    /// without a JDK.
    fn launch() -> Option<Launch> {
        let mut good = fixture_launch()?;
        // The geometry fixture is an outsider to the state graph. It uses the same private table.
        good.files.remove("fast/ShapesMixin");
        Some(good)
    }

    fn fixture_launch() -> Option<Launch> {
        let mut files = javac_release("17", "graph-mixins", SOURCES)?;
        files.retain(|name, _| {
            name.starts_with("fast/")
                || name.starts_with("solo/")
                || name.starts_with("other/")
                || name.starts_with("net/fabricmc/fabric/mixin/content/")
        });
        for name in [
            "other/Names",
            "other/Reflects",
            "other/OnPinned",
            "other/OnCache",
            "fast/Uses",
        ] {
            files.remove(name);
        }
        let mut pins = format!(
            "# a comment\ngroup\tfast\nrecognise\t{HOLDER}\tfast/HolderMixin\n\
             recognise\t{DEFINITION}\tfast/DefinitionMixin\n\
             with\t{HOLDER}\tfast/HolderMixin\nwith\t{DEFINITION}\tfast/DefinitionMixin\n"
        );
        for class in ["fast/HolderMixin", "fast/DefinitionMixin", "fast/Table"] {
            pins += &format!("class\t{class}\t{}\n", hex(&files[class]));
        }
        pins += &format!(
            "token\tfast\nprivate\tfast/Table\nprivate\tfast_\nkeep-method\t{MTH}\tisPowerOfTwo\n\
             keep-field\t{MTH}\tBITS\nabsent\tfast/Gone\n"
        );
        Some(Launch {
            files,
            parent: BTreeMap::new(),
            unknown: vec![],
            shadowed: vec![],
            configs: vec![
                config("fast", Some("fast.Plugin"), None),
                config("other", None, None),
                config("solo", None, None),
            ],
            refmaps: BTreeMap::new(),
            selected: vec![
                ("fast/HolderMixin", HOLDER),
                ("fast/DefinitionMixin", DEFINITION),
            ],
            pins,
            uncertain: vec![],
            incomplete: None,
            declined: vec![],
            scanned: true,
            unread: None,
        })
    }

    /// A Mixin that rewrites the shape classes, pinned with its helper.
    fn shape_launch() -> Option<Launch> {
        let mut good = fixture_launch()?;
        // They name the helper too, which would make them outsiders of this group.
        good.files.remove("fast/HolderMixin");
        good.files.remove("fast/DefinitionMixin");
        good.selected = vec![("fast/ShapesMixin", SHAPES)];
        good.pins = format!("group\tshapes\nrecognise\t{SHAPES}\tfast/ShapesMixin\ntoken\tfast\n");
        for class in ["fast/ShapesMixin", "fast/Table"] {
            good.pins += &format!("class\t{class}\t{}\n", hex(&good.files[class]));
        }
        Some(good)
    }

    /// A Mixin on `SharedConstants`, pinned with its helpers and the refmap its config names.
    fn version_launch() -> Option<Launch> {
        let mut good = fixture_launch()?;
        good.files
            .retain(|name, _| name == "fast/Plugin" || name == "fast/BasePlugin");
        good.pins = format!("group\tdemo\nrecognise\t{SHARED_CONSTANTS}\tdemo/VersionMixin\n");
        for class in ["demo/VersionMixin", "demo/LogBuilder", "demo/Log"] {
            let bytes = compiled(class);
            good.pins += &format!("class\t{class}\t{}\n", hex(&bytes));
            good.files.insert(class.into(), bytes);
        }
        let refmap = "07".repeat(32);
        good.pins += &format!("token\tdemo\nabsent\tdemo/Gone\nrefmap\tdemo.json\t{refmap}\n");
        good.selected = vec![("demo/VersionMixin", SHARED_CONSTANTS)];
        good.configs = vec![config("demo", Some("fast.Plugin"), Some("demo.json"))];
        good.refmaps = BTreeMap::from([("x.mixins.json".to_owned(), [7; 32])]);
        Some(good)
    }

    fn shape_method(owner: &str, name: &str, descriptor: &str) -> MethodRef {
        MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor
                .replace("Shape;", "Lnet/minecraft/world/phys/shapes/VoxelShape;"),
        }
    }

    /// `Block.box`, `BaseEntityBlock.box`, `Shapes.or`, `VoxelShape.move`, `AABB.getXsize`: which
    /// of them the shape gate leaves open.
    fn open_shape_calls(session: &mut HostSession) -> [bool; 5] {
        let ctx = session.enter();
        [
            (crate::runtime::BLOCK_CLASS, "box", "(DDDDDD)Shape;"),
            (
                "net/minecraft/world/level/block/BaseEntityBlock",
                "box",
                "(DDDDDD)Shape;",
            ),
            (SHAPES, "or", "(Shape;Shape;)Shape;"),
            (VOXEL_SHAPE, "move", "(DDD)Shape;"),
            (crate::runtime::voxel_shape::AABB, "getXsize", "()D"),
        ]
        .map(|(owner, name, desc)| ctx.shape_answer_open(&shape_method(owner, name, desc)))
    }

    /// The pack's other shape calls through `dispatch`, given a `shape`: each answers with a host
    /// shape and counts nothing.
    fn answers_shape_calls(ctx: &mut crate::runtime::hotspot_api::HostContext<'_, '_>, shape: &Value) {
        const BASE_ENTITY: &str = "net/minecraft/world/level/block/BaseEntityBlock";
        let sides = |sides: [f64; 6]| sides.map(Value::Float).to_vec();
        for (owner, name, descriptor, args) in [
            (
                crate::runtime::BLOCK_CLASS,
                "box",
                "(DDDDDD)Shape;",
                sides([0.0, 0.0, 0.0, 16.0, 8.0, 16.0]),
            ),
            (
                BASE_ENTITY,
                "box",
                "(DDDDDD)Shape;",
                sides([1.0, 0.0, 1.0, 15.0, 14.0, 15.0]),
            ),
            (
                crate::runtime::BLOCK_CLASS,
                "column",
                "(DDD)Shape;",
                [14.0, 0.0, 14.0].map(Value::Float).to_vec(),
            ),
            (SHAPES, "block", "()Shape;", vec![]),
            (
                SHAPES,
                "or",
                "(Shape;Shape;)Shape;",
                vec![shape.clone(), crate::runtime::voxel_shape::block_shape()],
            ),
        ] {
            let call = shape_method(owner, name, descriptor);
            let answer = ctx.call_member(crate::runtime::hotspot_api::Access::Static, call, None, &args);
            let host = ctx.host_for_test();
            assert_eq!(host.unknown_host_call_count(), 0, "{owner}.{name}");
            assert!(
                crate::runtime::voxel_shape_view(host, &answer.unwrap()).is_some(),
                "{owner}.{name}"
            );
        }
    }

    fn compiled(name: &str) -> Vec<u8> {
        static BUILT: OnceLock<BTreeMap<String, Vec<u8>>> = OnceLock::new();
        let built =
            BUILT.get_or_init(|| javac_release("17", "graph-mixins-extra", SOURCES).unwrap());
        built[name].clone()
    }

    impl Launch {
        /// The state-graph verdicts alone. No Mixin is marked for what its config plugin may edit;
        /// a gate that reads that mark needs [`Self::settle`].
        fn judge(&self) -> (Selection, Vec<String>) {
            self.judge_with(false)
        }

        /// The selection as the launcher settles it (`mixin/game.rs`, `build_or_load`): every
        /// config plugin is judged before the graph is.
        fn settle(&self) -> Selection {
            self.judge_with(true).0
        }

        fn judge_with(&self, plugins: bool) -> (Selection, Vec<String>) {
            let parsed: BTreeMap<&String, ClassFile> = self
                .files
                .iter()
                .filter_map(|(name, bytes)| Some((name, ClassFile::parse(bytes).ok()?)))
                .collect();
            let mut selected: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
            for (mixin, target) in &self.selected {
                let targets = selected.entry((*mixin).to_owned()).or_default();
                targets.insert((*target).to_owned());
            }
            let lookup = |name: &str| parsed.get(&name.to_owned());
            let mut selection = Selection::build(&selected, Vec::new(), &lookup);
            selection.store_fields(Some(crate::runtime::FieldStores::default()));
            if let Some(target) = self.incomplete {
                selection.mark_incomplete(&BTreeSet::from([target.to_owned()]));
            }
            if plugins {
                // The launcher installs no selection while a config is unread.
                let configs: Option<Vec<MixinConfig>> = self.configs.iter().cloned().collect();
                let plugins = selection.plugin_configs(&configs.unwrap(), &lookup);
                let mut scan = crate::runtime::PackScan::new([]).watch(plugins.watched());
                for (name, bytes) in &self.files {
                    scan.add(name, bytes);
                }
                selection.judge_plugins(&plugins, &lookup, &scan);
            }
            let pins = GraphPins::parse(&self.pins).unwrap();
            let mut names = NameScan::wanted(&pins, &selection).filter(|_| self.scanned);
            if let Some(names) = &mut names {
                for (name, bytes) in &self.files {
                    names.add(&format!("{name}.class"), bytes);
                }
                // From another worker's part of the scan.
                let mut other = NameScan::wanted(&pins, &selection).unwrap();
                for (entry, bytes) in &self.shadowed {
                    other.add(entry, bytes);
                }
                names.merge(other);
                if let Some(why) = self.unread {
                    names.fail(why.into());
                }
            }
            let refused = selection.judge_graph(
                &pins,
                &GraphEvidence {
                    configs: &self.configs,
                    refmaps: &self.refmaps,
                    bytes: &|name| {
                        if self.unknown.contains(&name) {
                            return Some(Supplied::Unknown("two copies".into()));
                        }
                        let own = self.files.get(name).cloned().map(Supplied::Mod);
                        own.or_else(|| self.parent.get(name).cloned().map(Supplied::Parent))
                    },
                    certain: &|target, mixin| {
                        Some(target) != self.incomplete && !self.uncertain.contains(&mixin)
                    },
                    names: names.as_ref(),
                },
            );
            // Exercise positive and refused groups, plugin edits and independently
            // pinned array initializers through the same codec as a launch.
            let decoded = Selection::from_bytes(&selection.to_bytes()).unwrap();
            assert_eq!(selection.graph, decoded.graph);
            (decoded, refused)
        }

        fn refused(&self) -> String {
            let (selection, refused) = self.judge();
            assert_eq!(selection.graph_proven(), 0, "{refused:?}");
            refused.join("; ")
        }

        /// A session of this launch: the whole way from the jar's Mixins to the block rules.
        /// Mod jars are linked over an empty primary jar, as in a HotSpot launch, so unselected
        /// classes in `self.files` stay config-gated.
        fn session(&self) -> HostSession {
            use std::io::Write as _;
            let jar_of = |entries: &[(&str, &[u8])]| {
                let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
                for (name, bytes) in entries {
                    zip.start_file(*name, zip::write::SimpleFileOptions::default())
                        .unwrap();
                    zip.write_all(bytes).unwrap();
                }
                NativeJar::from_bytes(&zip.finish().unwrap().into_inner()).unwrap()
            };
            let mut entries: Vec<(String, Vec<u8>)> = self
                .files
                .iter()
                .map(|(name, bytes)| (format!("{name}.class"), bytes.clone()))
                .collect();
            let mut listed = Vec::new();
            for package in [
                "fast",
                "solo",
                "other",
                "net/fabricmc/fabric/mixin/content",
                "net/caffeinemc/mods/lithium/mixin",
                "com/faboslav/friendsandfoes/common/mixin",
                "team/creative/creativecore/mixin",
                "malte0811/ferritecore/mixin",
                "org/embeddedt/modernfix/common/mixin",
            ] {
                let mixins: Vec<String> = self
                    .selected
                    .iter()
                    .map(|(m, _)| *m)
                    .chain(self.declined.iter().copied())
                    .filter_map(|m| m.strip_prefix(package)?.strip_prefix('/'))
                    .map(|m| m.replace('/', "."))
                    .collect();
                if mixins.is_empty() {
                    continue;
                }
                let path = format!("{}.mixins.json", package.replace('/', "_"));
                let json =
                    serde_json::json!({"package": package.replace('/', "."), "mixins": mixins});
                entries.push((path.clone(), json.to_string().into_bytes()));
                listed.push(path);
            }
            let mod_json = serde_json::json!({
                "schemaVersion": 1,
                "id": "m",
                "version": "1",
                "mixins": listed,
            });
            entries.push(("fabric.mod.json".into(), mod_json.to_string().into_bytes()));
            let refs: Vec<(&str, &[u8])> = entries
                .iter()
                .map(|(name, bytes)| (name.as_str(), bytes.as_slice()))
                .collect();
            let linked = jar_of(&refs);
            let primary = jar_of(&[(
                "fabric.mod.json",
                br#"{"schemaVersion":1,"id":"primary","version":"1"}"#,
            )]);
            let mut host = StdHost::with_counted_history().with_game_version("26.3");
            host.link_jar("m", &linked).unwrap();
            host.install_game_mixins(GameMixins::Selected(Arc::new(
                self.judge().0.with_empty_field_stores(),
            )));
            let mut session = HostSession::new(primary, host, Arc::new(Routes::default()));
            // What the launch hands over: the block rules read the selection from here (M1).
            let mut decisions: Vec<String> = self
                .selected
                .iter()
                .map(|(mixin, target)| {
                    let known = u8::from(!self.uncertain.contains(mixin));
                    format!("{mixin}\t{known}\t{target}").replace('/', ".")
                })
                .collect();
            for mixin in &self.declined {
                decisions.push(format!("{mixin}\t1\t").replace('/', "."));
            }
            if let Some(target) = self.incomplete {
                decisions.push(format!("?\t{target}"));
            }
            session.follow_launch_mixin_decisions(LaunchMixinDecisions::parse(&decisions).unwrap());
            session
        }

        /// The 26.3 host of this launch, for the version answers.
        fn version_host(&self) -> StdHost {
            self.host_of(self.judge().0)
        }

        /// The 26.3 host of this launch with its config plugins judged, for the answers that rest
        /// on what a Mixin's target became.
        fn settled_host(&self) -> StdHost {
            self.host_of(self.settle())
        }

        fn host_of(&self, selection: Selection) -> StdHost {
            let mut rows: Vec<String> = self
                .selected
                .iter()
                .map(|(mixin, target)| {
                    let known = u8::from(!self.uncertain.contains(mixin));
                    format!("{mixin}\t{known}\t{target}")
                })
                .collect();
            rows.extend(self.incomplete.map(|target| format!("?\t{target}")));
            let mut host = StdHost::new().with_game_version("26.3");
            host.set_launch_mixin_decisions(LaunchMixinDecisions::parse(&rows).unwrap());
            host.install_game_mixins(GameMixins::Selected(Arc::new(selection)));
            host
        }

        /// Whether Decaf counts a block's state graph in this launch.
        fn counts(&self) -> bool {
            let mut session = self.session();
            let mut ctx = session.enter();
            let ctor = MethodRef {
                owner: crate::runtime::BLOCK_CLASS.into(),
                name: "<init>".into(),
                descriptor: format!("(L{STATE}BlockBehaviour$Properties;)V"),
            };
            ctx.block_hooks(&ctor, &[]).unwrap().graph
        }

        /// Whether it counts `getBlock` of a vanilla block's default state.
        fn block_answer_counts(&self) -> bool {
            self.state_answer_counts("getBlock", "()Lnet/minecraft/world/level/block/Block;")
        }

        /// Whether it counts this answer of a vanilla block's default state.
        fn state_answer_counts(&self, name: &str, descriptor: &str) -> bool {
            let mut session = self.session();
            let answer = MethodRef {
                owner: format!("{STATE}BlockState"),
                name: name.into(),
                descriptor: descriptor.into(),
            };
            let state = "game/default-block-state/minecraft:stone";
            let state = crate::runtime::game_object::server_value(state.into());
            session.enter().block_state_answer_hooked(&answer, &state)
        }

        fn with(&self, change: impl FnOnce(&mut Self)) -> Self {
            let mut launch = self.clone();
            change(&mut launch);
            launch
        }
    }

    #[test]
    fn a_graph_pin_cannot_override_the_runtime_plugin_check() {
        let Some(good) = launch() else { return };
        let (mut selection, _) = good.judge();
        assert_eq!(selection.graph_proven(), 2);
        let pins = GraphPins::parse(&good.pins).unwrap();
        let mut names = NameScan::wanted(&pins, &selection).unwrap();
        for (name, bytes) in &good.files {
            names.add(&format!("{name}.class"), bytes);
        }
        // The launch resource has an idle plugin, but the runtime index also
        // contains an unreadable plugin governing these Mixins.
        let plugins = selection.plugin_configs(
            &[config("fast", Some("fast.Missing"), None).unwrap()],
            &|_| None,
        );
        assert_eq!(
            selection
                .judge_plugins(&plugins, &|_| None, &crate::runtime::PackScan::new([]))
                .len(),
            2
        );
        let refused = selection.judge_graph(
            &pins,
            &GraphEvidence {
                configs: &good.configs,
                refmaps: &good.refmaps,
                bytes: &|name| good.files.get(name).cloned().map(Supplied::Mod),
                certain: &|_, _| true,
                names: Some(&names),
            },
        );
        assert!(
            refused.iter().any(|reason| reason.contains("opaque")),
            "{refused:?}"
        );
        let decoded = Selection::from_bytes(&selection.to_bytes()).unwrap();
        for judged in [selection, decoded] {
            assert_eq!(judged.graph_proven(), 0);
            assert!(!judged.plugin_edits_harmless(HOLDER, "fast/HolderMixin"));
        }
    }

    #[test]
    fn a_pinned_set_keeps_the_graph_and_any_change_to_it_counts() {
        let Some(good) = launch() else { return };
        let (selection, refused) = good.judge();
        assert_eq!((selection.graph_proven(), refused), (2, vec![]));
        assert!(!good.counts());

        // The same Mixins, one byte away from the pinned files: the graph counts again.
        for class in ["fast/HolderMixin", "fast/DefinitionMixin", "fast/Table"] {
            let changed = good.with(|l| {
                // The source file's name in the debug data: still the same code.
                let bytes = l.files.get_mut(class).unwrap();
                let at = bytes.windows(5).position(|w| w == b".java").unwrap();
                bytes[at + 1] = b'k';
            });
            assert_eq!(
                changed.refused(),
                format!("fast: {class} is another version")
            );
            assert!(changed.counts(), "{class}");
        }
        let missing = good.with(|l| {
            l.files.remove("fast/Table");
        });
        assert_eq!(missing.refused(), "fast: fast/Table is missing");
        assert!(missing.counts());

        // Each of the two is only right with the other.
        for (left_out, target) in good.selected.clone() {
            let alone = good.with(|l| l.selected.retain(|(m, _)| *m != left_out));
            assert_eq!(
                alone.refused(),
                format!("fast: {left_out} is not surely selected on {target}")
            );
            assert!(alone.counts(), "{left_out}");
            // Listed, but its plugin's decision is not known: the game may run without it.
            let unsure = good.with(|l| l.uncertain.push(left_out));
            assert_eq!(unsure.refused(), alone.refused());
            assert!(unsure.counts(), "{left_out}");
        }
        let present = good.with(|l| {
            let bytes = l.files["other/Bystander"].clone();
            l.files.insert("fast/Gone".into(), bytes);
        });
        assert_eq!(present.refused(), "fast: fast/Gone is present");
        assert!(present.counts());
    }

    #[test]
    fn an_unknown_mixin_beside_a_pinned_one_counts() {
        let Some(good) = launch() else { return };
        let beside = good.with(|l| l.selected.push(("other/Unknown", HOLDER)));
        let (selection, refused) = beside.judge();
        // The pinned pair is still what it was; the other Mixin is what counts.
        assert_eq!((selection.graph_proven(), refused), (2, vec![]));
        assert!(beside.counts());
    }

    #[test]
    fn a_class_that_names_the_pinned_types_counts_unless_it_was_read() {
        let Some(good) = launch() else { return };
        for (class, why) in [
            ("other/Names", "names fast/Table"),
            ("other/Reflects", "names fast/Table"),
            ("other/OnPinned", "is a mixin that names fast/HolderMixin"),
        ] {
            let bytes = compiled(class);
            let named = good.with(|l| {
                l.files.insert(class.into(), bytes.clone());
            });
            assert_eq!(named.refused(), format!("fast: {class} {why}"));
            assert!(named.counts(), "{class}");
            // The same class, read and pinned.
            let read = named.with(|l| l.pins += &format!("reader\t{class}\t{}\n", hex(&bytes)));
            assert_eq!(read.judge().0.graph_proven(), 2, "{class}");
            assert!(!read.counts());
            for edited in [
                read.with(|l| l.incomplete = Some(class)),
                read.with(|l| l.selected.push(("other/SineMixin", class))),
            ] {
                assert_eq!(edited.refused(), format!("fast: {class} {why}"));
            }
            // And another version of it.
            let changed = read.with(|l| l.files.get_mut(class).unwrap().push(0));
            assert_eq!(changed.refused(), format!("fast: {class} {why}"));
        }
        let unscanned = good.with(|l| l.scanned = false);
        assert_eq!(
            unscanned.refused(),
            "fast: the launch's classes were not scanned"
        );
        assert!(unscanned.counts());
        let unread = good.with(|l| l.unread = Some("b.jar: broken"));
        assert_eq!(unread.refused(), "fast: b.jar: broken");
        assert!(unread.counts());
    }

    #[test]
    fn a_mixin_on_the_game_methods_the_pinned_code_uses_counts() {
        let Some(good) = launch() else { return };
        let on_mth = |mixin: &'static str| good.with(|l| l.selected.push((mixin, MTH)));
        let sine = on_mth("other/SineMixin");
        assert_eq!(sine.judge().1, Vec::<String>::new());
        assert!(!sine.counts());
        for (mixin, name) in [
            ("other/PowerMixin", "isPowerOfTwo"),
            ("other/BitsMixin", "BITS"),
            ("other/ClinitMixin", "BITS"),
            ("other/LocalArrayMixin", "BITS"),
            ("other/ArrayStoreMixin", "BITS"),
        ] {
            let changed = on_mth(mixin);
            assert_eq!(
                changed.refused(),
                format!("fast: {mixin} may change {MTH}.{name}")
            );
            assert!(changed.counts(), "{mixin}");
        }
    }

    #[test]
    fn graph_helpers_need_complete_selection_even_with_no_visible_edits() {
        let Some(good) = launch() else { return };
        let unrelated = good.with(|l| l.incomplete = Some("other/Unrelated"));
        assert!(!unrelated.counts());
        for (owner, visible) in [("fast/Table", false), (MTH, false), (MTH, true)] {
            let changed = good.with(|l| {
                l.incomplete = Some(owner);
                if visible {
                    l.selected.push(("other/SineMixin", MTH));
                }
            });
            let (decoded, reasons) = changed.judge();
            assert!(!decoded.complete(owner));
            assert_eq!(decoded.graph_proven(), 0, "{owner} {visible}: {reasons:?}");
            assert!(changed.counts(), "{owner} {visible}");
        }
    }

    #[test]
    fn graph_helpers_use_effective_targets_even_without_a_literal_reference() {
        let Some(good) = launch() else { return };
        // The class names Mth, but the launch remapped its target to the pinned table.
        let changed = good.with(|l| l.selected.push(("other/SineMixin", "fast/Table")));
        assert!(changed.refused().contains("fast/Table"));
        assert!(changed.counts());
    }

    #[test]
    fn keep_rules_require_a_harmless_plugin_and_unremapped_selectors() {
        let Some(good) = launch() else { return };
        for config in [
            config("other", Some("fast.EditingPlugin"), None),
            config("other", None, Some("other.refmap.json")),
        ] {
            let changed = good.with(|l| {
                l.selected.push(("other/SineMixin", MTH));
                l.configs[1] = config;
            });
            assert!(changed.refused().contains("other/SineMixin"));
            assert!(changed.counts());
        }
    }

    #[test]
    fn an_independent_array_cache_needs_its_exact_mixin_and_helper() {
        let Some(mut good) = launch() else { return };
        let mixin = "other/CacheMixin";
        good.selected.push((mixin, MTH));
        assert!(good.refused().contains("BITS"));
        good.pins += &format!(
            "group\tcache\narray-cache\t{MTH}\t{mixin}\nclass\t{mixin}\t{}\nclass\tother/Cache\t{}\ntoken\tCache\n",
            hex(&good.files[mixin]),
            hex(&good.files["other/Cache"])
        );
        assert_eq!(good.judge().1, Vec::<String>::new());
        // Pinned just as well, but the helper's constants name the field.
        let names = good.with(|l| {
            let bytes = compiled("other/CacheOfBits");
            let old = hex(&l.files["other/Cache"]);
            l.pins = l.pins.replace(&old, &hex(&bytes));
            l.files.insert("other/Cache".into(), bytes);
        });
        assert!(names.refused().contains("BITS"));
        assert!(
            good.with(|l| l.uncertain.push(mixin))
                .refused()
                .contains("BITS")
        );
        for name in [mixin, "other/Cache"] {
            let changed = good.with(|l| l.files.get_mut(name).unwrap().push(0));
            assert!(changed.refused().contains("BITS"));
        }
        let woven = good.with(|l| {
            l.files
                .insert("other/OnCache".into(), compiled("other/OnCache"));
        });
        assert!(woven.refused().contains("BITS"));
        for changed in [
            good.with(|l| l.incomplete = Some("other/Cache")),
            good.with(|l| l.selected.push(("other/SineMixin", "other/Cache"))),
        ] {
            assert!(changed.refused().contains("BITS"));
        }
    }

    /// Friends & Foes' shape: an empty Mixin on `Block` extends an empty one on `BlockBehaviour`.
    /// Neither class shows what their config's plugin does to the targets, so a plugin that may
    /// edit either one closes every answer that rests on it, through the child as well.
    #[test]
    fn a_plugin_that_may_edit_one_target_closes_an_empty_mixin_chain() {
        const BEHAVIOUR: &str = "net/minecraft/world/level/block/state/BlockBehaviour";
        let Some(mut good) = launch() else { return };
        let hook = |name: &str, body: &str| {
            format!(
                "package plug; import org.objectweb.asm.tree.ClassNode; import org.spongepowered.asm.mixin.extensibility.IMixinInfo; public class {name} {{ public void postApply(String t, ClassNode c, String m, IMixinInfo i) {{ {body} }} }}"
            )
        };
        let reads = hook("Reads", "if (c.access == 0) System.out.println(t);");
        let parent = hook(
            "EditsParent",
            "if (t.equals(\"net.minecraft.world.level.block.state.BlockBehaviour\")) c.access = 1;",
        );
        let child = hook("EditsChild", "if (m.equals(\"empty.Child\")) c.access = 1;");
        let classes = javac_release(
            "17",
            "empty-mixin-chain",
            &[
                (
                    "org/objectweb/asm/tree/ClassNode.java",
                    "package org.objectweb.asm.tree; public class ClassNode { public int access; }",
                ),
                (
                    "org/spongepowered/asm/mixin/extensibility/IMixinInfo.java",
                    "package org.spongepowered.asm.mixin.extensibility; public interface IMixinInfo {}",
                ),
                (
                    "empty/Parent.java",
                    "package empty; @org.spongepowered.asm.mixin.Mixin(targets = \"net.minecraft.world.level.block.state.BlockBehaviour\") public class Parent {}",
                ),
                (
                    "empty/Child.java",
                    "package empty; @org.spongepowered.asm.mixin.Mixin(targets = \"net.minecraft.world.level.block.Block\") public abstract class Child extends Parent {}",
                ),
                ("plug/Reads.java", &reads),
                ("plug/EditsParent.java", &parent),
                ("plug/EditsChild.java", &child),
            ],
        )
        .unwrap();
        good.files.extend(
            classes
                .into_iter()
                .filter(|(name, _)| name.starts_with("empty/") || name.starts_with("plug/")),
        );
        good.selected = vec![
            ("empty/Child", crate::runtime::BLOCK_CLASS),
            ("empty/Parent", BEHAVIOUR),
        ];
        // The config's plugin, and whether each class still keeps the JVM's identity methods.
        for (plugin, block, behaviour) in [
            (None, true, true),
            (Some("plug.Reads"), true, true),
            (Some("plug.EditsParent"), false, false),
            (Some("plug.EditsChild"), false, true),
            (Some("fast.EditingPlugin"), false, false),
            (Some("fast.PreEditingPlugin"), false, false),
            (Some("plug.Gone"), false, false),
        ] {
            let launch = good.with(|l| l.configs.push(config("empty", plugin, None)));
            let host = launch.settled_host();
            for (class, kept) in [(crate::runtime::BLOCK_CLASS, block), (BEHAVIOUR, behaviour)] {
                assert_eq!(
                    host.keyed_by_identity(&[class.to_owned()]),
                    kept,
                    "{plugin:?} {class}"
                );
            }
            // A plain config over the same package does not excuse the plugin of another.
            let second = launch.with(|l| l.configs.insert(0, config("empty", None, None)));
            assert_eq!(
                second
                    .settled_host()
                    .keyed_by_identity(&[crate::runtime::BLOCK_CLASS.to_owned()]),
                block,
                "{plugin:?}"
            );
        }
    }

    #[test]
    #[ignore = "requires the 26.3 Friends & Foes jar and JDK"]
    fn real_empty_block_mixin_chain_requires_both_constructors() {
        use std::io::Read;
        const CHILD: &str = "com/faboslav/friendsandfoes/common/mixin/LightningRodBlockBlockMixin";
        const PARENT: &str =
            "com/faboslav/friendsandfoes/common/mixin/LightningRodAbstractBlockMixin";
        const PKG: &str = "com.faboslav.friendsandfoes.common.mixin";
        let root = std::path::PathBuf::from(std::env::var_os("DECAF_BLOCK_CACHE_JARS").unwrap());
        let jar = std::fs::File::open(root.join("friendsandfoes-fabric-5.0.6+mc26.3.jar")).unwrap();
        let mut zip = zip::ZipArchive::new(jar).unwrap();
        let mut good = launch().unwrap();
        good.selected = vec![
            (CHILD, crate::runtime::BLOCK_CLASS),
            (
                PARENT,
                "net/minecraft/world/level/block/state/BlockBehaviour",
            ),
        ];
        good.configs.push(config(PKG, None, None));
        for name in [CHILD, PARENT] {
            let mut bytes = Vec::new();
            zip.by_name(&format!("{name}.class"))
                .unwrap()
                .read_to_end(&mut bytes)
                .unwrap();
            good.files.insert(name.into(), bytes);
        }
        assert!(good.judge().0.is_opaque(crate::runtime::BLOCK_CLASS, CHILD));
        let bases = [
            crate::runtime::BLOCK_CLASS.to_owned(),
            "net/minecraft/world/level/block/state/BlockBehaviour".to_owned(),
        ];
        assert!(good.settled_host().keyed_by_identity(&bases));
        // The plugin the mod ships: both of its hooks are a bare return.
        let shipped = good.with(|l| {
            let plugin = format!("{PKG}.plugin.FriendsAndFoesMixinPlugin");
            let name = plugin.replace('.', "/");
            let mut bytes = Vec::new();
            zip.by_name(&format!("{name}.class"))
                .unwrap()
                .read_to_end(&mut bytes)
                .unwrap();
            l.files.insert(name, bytes);
            *l.configs.last_mut().unwrap() = config(PKG, Some(&plugin), None);
        });
        assert!(shipped.settled_host().keyed_by_identity(&bases));
        let missing_parent = good.with(|l| l.selected.retain(|(name, _)| *name != PARENT));
        assert!(!missing_parent.settled_host().keyed_by_identity(&bases));
        let edited = good.with(|l| {
            l.configs
                .push(config(PKG, Some("fast.EditingPlugin"), None))
        });
        // Only the plugin makes the parent opaque: it extends no Mixin.
        assert!(!good.settle().is_opaque(&bases[1], PARENT));
        assert!(edited.settle().is_opaque(&bases[1], PARENT));
        assert!(!edited.settled_host().keyed_by_identity(&bases));
        assert!(!good.counts());
        for name in [CHILD, PARENT] {
            assert!(
                good.with(|l| {
                    let bytes = l.files.get_mut(name).unwrap();
                    let i = bytes
                        .windows(5)
                        .position(|w| matches!(w, [0x2a, 0xb7, _, _, 0xb1]))
                        .unwrap();
                    bytes[i..i + 5].copy_from_slice(&[0x01, 0xbf, 0x00, 0x00, 0xb1]);
                })
                .counts(),
                "{name}"
            );
        }
        assert!(
            good.with(|l| l
                .configs
                .push(config(PKG, Some("fast.EditingPlugin"), None)))
                .counts()
        );
    }

    #[test]
    #[ignore = "requires the 26.3 Lithium jar and JDK"]
    fn real_lithium_block_cache_with_sine_initializer() {
        use std::io::Read;
        const SINE: &str = "net/caffeinemc/mods/lithium/mixin/math/sine_lut/MthMixin";
        const LUT: &str = "net/caffeinemc/mods/lithium/common/util/math/CompactSineLUT";
        const PKG: &str = "net.caffeinemc.mods.lithium.mixin";
        let root = std::path::PathBuf::from(std::env::var_os("DECAF_BLOCK_CACHE_JARS").unwrap());
        let jar = std::fs::File::open(root.join("lithium-fabric-0.26.5+mc26.3.jar")).unwrap();
        let mut zip = zip::ZipArchive::new(jar).unwrap();
        let mut good = launch().unwrap();
        good.pins = TABLE.to_owned();
        good.selected = vec![(LITHIUM_BLOCK, crate::runtime::BLOCK_CLASS), (SINE, MTH)];
        good.configs.push(config(PKG, None, None));
        for name in [
            LITHIUM_BLOCK,
            SINE,
            LUT,
            "net/caffeinemc/mods/lithium/common/util/collections/Object2BooleanCacheTable",
            "net/caffeinemc/mods/lithium/common/util/collections/Object2BooleanCacheTable$Node",
        ] {
            let mut bytes = Vec::new();
            zip.by_name(&format!("{name}.class"))
                .unwrap()
                .read_to_end(&mut bytes)
                .unwrap();
            good.files.insert(name.into(), bytes);
        }
        // No FerriteCore group is active. The Block initializer still needs the scan.
        {
            let mut session = good.session();
            let ctx = session.enter();
            for (target, expected) in [(crate::runtime::BLOCK_CLASS, LITHIUM_BLOCK), (MTH, SINE)] {
                let actual = ctx.mixin_selection(target).unwrap();
                assert!(
                    matches!(actual.mixins.as_slice(), [m] if m.name == expected && m.certain),
                    "{target}: {actual:?}"
                );
            }
        }
        assert!(!good.counts());
        for name in [SINE, LUT] {
            assert!(
                good.with(|l| {
                    let bytes = l.files.get_mut(name).unwrap();
                    let i = bytes.windows(5).position(|w| w == b".java").unwrap();
                    bytes[i + 1] = b'J';
                })
                .counts(),
                "{name}"
            );
        }
        assert!(good.with(|l| l.uncertain.push(SINE)).counts());
        assert!(good.with(|l| l.scanned = false).counts());
        assert!(good.with(|l| l.unread = Some("unreadable jar")).counts());
        assert!(
            good.with(|l| l.selected.push(("other/PowerMixin", MTH)))
                .counts()
        );
        for cfg in [
            config(PKG, Some("fast.EditingPlugin"), None),
            config(PKG, None, Some("other.refmap.json")),
        ] {
            assert!(good.with(|l| *l.configs.last_mut().unwrap() = cfg).counts());
        }
    }

    /// The Mixins a 198-mod pack selected on the shape classes while its `Block.box` calls were
    /// counted: every pinned one, the two that only add getters, and modernfix's `UtilMixin` on
    /// `makeExecutor`, whose vote was not known.
    #[test]
    #[ignore = "requires the 26.3 Lithium, CreativeCore, FerriteCore and ModernFix jars and JDK"]
    fn real_shape_mixins_open_the_compared_calls() {
        use std::io::Read;
        const EXECUTOR: &str =
            "org/embeddedt/modernfix/common/mixin/perf/thread_priorities/UtilMixin";
        const GETTERS: [(&str, &str); 2] = [
            (
                "net/caffeinemc/mods/lithium/mixin/minimal_nonvanilla/collisions/empty_space/ArrayVoxelShapeInvoker",
                ARRAY_VOXEL_SHAPE,
            ),
            (
                "net/caffeinemc/mods/lithium/mixin/minimal_nonvanilla/collisions/empty_space/BitSetDiscreteVoxelShapeAccessor",
                "net/minecraft/world/phys/shapes/BitSetDiscreteVoxelShape",
            ),
        ];
        let root = std::path::PathBuf::from(std::env::var_os("DECAF_BLOCK_CACHE_JARS").unwrap());
        let mut jars = [
            "lithium-fabric-0.26.5+mc26.3.jar",
            "CreativeCore_FABRIC_v2.14.25_mc26.3.jar",
            "ferritecore-9.0.0-fabric.jar",
            "modernfix-5.27.21-build.1.jar",
        ]
        .map(|jar| zip::ZipArchive::new(std::fs::File::open(root.join(jar)).unwrap()).unwrap());
        let mut good = launch().unwrap();
        good.pins = TABLE.to_owned();
        good.selected = GETTERS.to_vec();
        good.selected.push((EXECUTOR, UTIL));
        good.uncertain.push(EXECUTOR);
        let mut names = BTreeSet::new();
        for group in &GraphPins::committed().groups {
            if !group.recognise.iter().any(|(t, _)| is_shape_class(t)) {
                continue;
            }
            for (target, mixin) in &group.recognise {
                good.selected.push((mixin.as_str(), target.as_str()));
            }
            names.extend(group.classes.keys().chain(group.readers.keys()).cloned());
        }
        names.extend(good.selected.iter().map(|(mixin, _)| (*mixin).to_owned()));
        for name in names {
            let bytes = jars.iter_mut().find_map(|jar| {
                let mut bytes = Vec::new();
                let mut file = jar.by_name(&format!("{name}.class")).ok()?;
                file.read_to_end(&mut bytes).unwrap();
                Some(bytes)
            });
            good.files.insert(name, bytes.unwrap());
        }
        for package in [
            "net.caffeinemc.mods.lithium.mixin",
            "team.creative.creativecore.mixin",
            "malte0811.ferritecore.mixin",
            "org.embeddedt.modernfix.common.mixin",
        ] {
            good.configs.push(config(package, None, None));
        }
        let (selection, refused) = good.judge();
        assert_eq!((selection.shapes_proven(), refused), (16, vec![]));
        let mut session = good.session();
        assert_eq!(
            open_shape_calls(&mut session),
            [true, true, true, false, true]
        );
        // The gate's verdict is not the answer: the call still has to get through.
        answers_shape_calls(&mut session.enter(), &crate::runtime::voxel_shape::block_shape());
        // Each mod's Mixins are needed, as the exact files. Only lithium has one on `AABB`.
        for (name, aabb) in [
            (
                "net/caffeinemc/mods/lithium/common/shapes/VoxelShapeSimpleCube",
                false,
            ),
            ("team/creative/creativecore/mixin/VoxelShapeAccessor", true),
            ("malte0811/ferritecore/hash/ArrayVoxelShapeHash", true),
        ] {
            let changed = good.with(|l| {
                let bytes = l.files.get_mut(name).unwrap();
                let at = bytes.windows(5).position(|w| w == b".java").unwrap();
                bytes[at + 1] = b'J';
            });
            assert_eq!(
                open_shape_calls(&mut changed.session()),
                [false, false, false, false, aabb],
                "{name}"
            );
        }
    }

    /// Whether the built-in name and the seeded current version's data format are answered. No
    /// proof here ever opens a direct call.
    fn version_answers(host: &StdHost) -> [bool; 2] {
        for (name, descriptor) in [
            ("getProtocolVersion", "()I"),
            ("getCurrentVersion", "()Lnet/minecraft/WorldVersion;"),
            ("setVersion", "(Lnet/minecraft/WorldVersion;)V"),
        ] {
            assert!(
                !host.game_method_exact(SHARED_CONSTANTS, name, descriptor),
                "{name}"
            );
        }
        let current = crate::runtime::host_neoforge_loader::world_version("26.3");
        let fresh = crate::runtime::host_neoforge_loader::world_version_fresh("26.3");
        assert!(!host.exact_version_query(Some(&fresh)));
        [None, Some(&current)].map(|version| host.exact_version_query(version))
    }

    #[test]
    fn a_pinned_version_mixin_opens_only_the_two_version_answers() {
        let Some(good) = version_launch() else { return };
        let (selection, refused) = good.judge();
        assert_eq!((selection.versions_proven(), refused), (1, vec![]));
        assert_eq!(
            (selection.graph_proven(), selection.shapes_proven()),
            (0, 0)
        );
        // B7: exact_version_query routes through admits_game_member with no residual exemption,
        // so unproven DetectedVersion / SharedConstants initializers count even with pinned Mixins.
        assert_eq!(version_answers(&good.version_host()), [false, false]);
        // A config that maps nothing needs no refmap pin, and a plain class may use the logger.
        let plain = good.with(|l| {
            l.configs = vec![config("demo", None, None)];
            l.refmaps.clear();
            l.files.insert("demo/Plain".into(), compiled("demo/Plain"));
        });
        assert_eq!(version_answers(&plain.version_host()), [false, false]);

        let mut late = good.version_host();
        late.note_late_selection();
        assert_eq!(version_answers(&late), [false, false]);
        let unmapped = good.configs.clone();
        let mut added = good.version_host();
        assert!(!added.note_graph_configs(&unmapped));
        assert!(
            added.note_graph_configs(&[
                unmapped[0].clone(),
                config("demo", None, Some("late.json")),
            ])
        );
        assert_eq!(version_answers(&added), [false, false]);
    }

    /// Friends & Foes stores `CHECK_DATA_FIXER_SCHEMA` beside Distant Horizons' Mixin. The class's
    /// statics are not exact under it, but this one keeps its value.
    #[test]
    fn a_pinned_version_mixin_keeps_the_schema_flag_unless_it_may_change_it() {
        let Some(logs) = version_launch() else { return };
        // The pinned Mixin calls a logger whose class nobody knows: the flag may be off.
        assert!(!logs.version_host().schema_flag_kept());
        let pinned = |mixin: &'static str| {
            logs.with(|l| {
                let old = hex(&l.files.remove("demo/VersionMixin").unwrap());
                let bytes = compiled(mixin);
                l.pins = l
                    .pins
                    .replace("demo/VersionMixin", mixin)
                    .replace(&old, &hex(&bytes));
                l.files.insert(mixin.into(), bytes);
                l.selected = vec![(mixin, SHARED_CONSTANTS)];
            })
        };
        let good = pinned("demo/QuietVersion");
        let host = good.version_host();
        assert!(!host.game_class_statics_exact(SHARED_CONSTANTS));
        assert!(host.schema_flag_kept());

        // Pinned just as well, so the version answers stay, but the flag may be off.
        for mixin in ["demo/ClearsFlag", "demo/SkipsFlag"] {
            let changes = pinned(mixin);
            assert_eq!(changes.judge().0.versions_proven(), 1, "{mixin}");
            assert!(!changes.version_host().schema_flag_kept(), "{mixin}");
        }

        for (why, launch) in [
            (
                "another version of the logger",
                good.with(|l| {
                    let bytes = l.files.get_mut("demo/Log").unwrap();
                    let at = bytes.windows(5).position(|w| w == b".java").unwrap();
                    bytes[at + 1] = b'k';
                }),
            ),
            (
                "an unproven Mixin beside it",
                good.with(|l| {
                    let bytes = compiled("demo/SetsVersion");
                    l.pins += &format!("reader\tdemo/SetsVersion\t{}\n", hex(&bytes));
                    l.files.insert("demo/SetsVersion".into(), bytes);
                    l.selected.push(("demo/SetsVersion", SHARED_CONSTANTS));
                }),
            ),
            (
                "an uncertain plugin decision",
                good.with(|l| l.uncertain.push("demo/QuietVersion")),
            ),
            (
                "an incomplete selection",
                good.with(|l| l.incomplete = Some(SHARED_CONSTANTS)),
            ),
        ] {
            assert!(!launch.version_host().schema_flag_kept(), "{why}");
        }
        let mut late = good.version_host();
        late.note_late_selection();
        assert!(!late.schema_flag_kept());
    }

    #[test]
    fn a_version_mixin_that_is_not_exactly_the_pinned_one_counts() {
        let Some(good) = version_launch() else { return };
        let edited = |class: &str| {
            good.with(|l| {
                let bytes = l.files.get_mut(class).unwrap();
                let at = bytes.windows(5).position(|w| w == b".java").unwrap();
                bytes[at + 1] = b'k';
            })
        };
        let named = |class: &str| {
            good.with(|l| {
                l.files.insert(class.into(), compiled(class));
            })
        };
        let refmap = |digest: Option<[u8; 32]>| {
            good.with(|l| {
                l.refmaps = digest
                    .map(|digest| ("x.mixins.json".to_owned(), digest))
                    .into_iter()
                    .collect();
            })
        };
        let config_of =
            |plugin, refmap| good.with(|l| l.configs = vec![config("demo", plugin, refmap)]);
        for (launch, why) in [
            (edited("demo/VersionMixin"), "is another version"),
            (edited("demo/LogBuilder"), "is another version"),
            (edited("demo/Log"), "is another version"),
            (named("demo/NamesLog"), "is a mixin that names demo/Log"),
            (good.with(|l| l.unknown.push("demo/Log")), "two copies"),
            (
                good.with(|l| l.selected.push(("demo/NamesLog", "demo/Log"))),
                "a Mixin may change pinned class demo/Log",
            ),
            (
                good.with(|l| {
                    l.files.insert("demo/Gone".into(), compiled("demo/Plain"));
                }),
                "demo/Gone is present",
            ),
            // The refmap: another text, one nobody read, another name, or a second config's.
            (refmap(Some([8; 32])), "names a refmap"),
            (refmap(None), "names a refmap"),
            (
                config_of(Some("fast.Plugin"), Some("other.json")),
                "names a refmap",
            ),
            (
                good.with(|l| l.configs.push(config("demo", None, Some("other.json")))),
                "names a refmap",
            ),
            (
                config_of(Some("fast.Missing"), Some("demo.json")),
                "may edit its target",
            ),
            (good.with(|l| l.configs.push(None)), "may edit its target"),
            (good.with(|l| l.scanned = false), "were not scanned"),
            (good.with(|l| l.unread = Some("a bad jar")), "a bad jar"),
        ] {
            let (selection, refused) = launch.judge();
            let refused = refused.join("; ");
            assert!(refused.contains(why), "{why}: {refused}");
            assert_eq!(selection.versions_proven(), 0, "{why}");
            assert_eq!(
                version_answers(&launch.version_host()),
                [false, false],
                "{why}"
            );
        }
    }

    #[test]
    fn a_proven_version_mixin_does_not_answer_for_its_launch() {
        let Some(good) = version_launch() else { return };
        // The same shape, with a call that does change the version. Alone it is no pinned Mixin.
        let setter = |l: &mut Launch| {
            l.files
                .insert("demo/SetsVersion".into(), compiled("demo/SetsVersion"));
        };
        let alone = good.with(|l| {
            setter(l);
            l.selected = vec![("demo/SetsVersion", SHARED_CONSTANTS)];
        });
        assert_eq!(alone.judge().0.versions_proven(), 0);
        assert_eq!(version_answers(&alone.version_host()), [false, false]);
        // Beside the pinned one, and even read as harmless to the logger, it still counts.
        let beside = good.with(|l| {
            setter(l);
            l.selected.push(("demo/SetsVersion", SHARED_CONSTANTS));
            let hash = hex(&l.files["demo/SetsVersion"]);
            l.pins += &format!("reader\tdemo/SetsVersion\t{hash}\n");
        });
        assert_eq!(beside.judge().0.versions_proven(), 1);
        for launch in [
            beside,
            good.with(|l| l.uncertain.push("demo/VersionMixin")),
            good.with(|l| l.incomplete = Some(SHARED_CONSTANTS)),
        ] {
            assert_eq!(version_answers(&launch.version_host()), [false, false]);
        }
        // A Mixin on another class the answers rest on.
        for owner in [
            "net/minecraft/DetectedVersion",
            "net/minecraft/WorldVersion",
        ] {
            let hooked = good.with(|l| {
                let bytes = compiled("demo/Plain");
                l.files.insert("demo/Plain".into(), bytes);
                l.selected.push(("demo/Plain", owner));
            });
            assert_eq!(
                version_answers(&hooked.version_host()),
                [false, false],
                "{owner}"
            );
        }
    }

    #[test]
    #[ignore = "requires the 26.3 Distant Horizons jar and JDK"]
    fn the_real_version_mixin_opens_the_two_answers() {
        use std::io::Read;
        const DH: &str = "com/seibel/distanthorizons/fabric/mixins/client/MixinSharedConstants";
        const REFMAP: &str = "DistantHorizons.fabric.mixins-refmap.json";
        let root = std::path::PathBuf::from(std::env::var_os("DECAF_BLOCK_CACHE_JARS").unwrap());
        let jar = root.join("DistantHorizons-3.4.0-26.3-fabric-neoforge.jar");
        let mut jar = zip::ZipArchive::new(std::fs::File::open(jar).unwrap()).unwrap();
        let mut good = version_launch().unwrap();
        good.files.clear();
        for index in 0..jar.len() {
            let mut entry = jar.by_index(index).unwrap();
            let name = entry.name().unwrap().into_owned();
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes).unwrap();
            if name == REFMAP {
                good.refmaps = BTreeMap::from([("x.mixins.json".to_owned(), sha256(&bytes))]);
            } else if let Some(class) = name.strip_suffix(".class") {
                good.files.insert(class.to_owned(), bytes);
            }
        }
        good.pins = TABLE.to_owned();
        good.selected = vec![(DH, SHARED_CONSTANTS)];
        good.configs = vec![config(
            "com.seibel.distanthorizons.fabric.mixins",
            Some("com.seibel.distanthorizons.fabric.mixins.FabricMixinPlugin"),
            Some(REFMAP),
        )];
        let (selection, refused) = good.judge();
        assert_eq!((selection.versions_proven(), refused), (1, vec![]));
        assert_eq!(version_answers(&good.version_host()), [true, true]);
        assert!(good.version_host().schema_flag_kept());
        for changed in [
            good.with(|l| l.files.get_mut(DH).unwrap().push(0)),
            good.with(|l| l.refmaps.clear()),
            good.with(|l| {
                let bytes = l.files[DH].clone();
                l.files
                    .insert("net/irisshaders/iris/api/v0/IrisApi".into(), bytes);
            }),
        ] {
            assert_eq!(version_answers(&changed.version_host()), [false, false]);
            assert!(!changed.version_host().schema_flag_kept());
        }
    }

    #[test]
    fn an_accessor_needed_by_a_pinned_group_must_itself_be_trusted() {
        let Some(mut good) = launch() else { return };
        // Required by the group, but not itself one of the recognised Mixins.
        let companion = "other/fast/HolderAccess";
        good.pins += &format!(
            "with\t{HOLDER}\t{companion}\nclass\t{companion}\t{}\n",
            hex(&good.files[companion])
        );
        assert!(good.refused().contains("not surely selected"));
        good.selected.push((companion, HOLDER));
        assert_eq!(good.judge().0.graph_proven(), 2);
        assert!(
            good.with(|l| l.uncertain.push(companion))
                .refused()
                .contains("not surely selected")
        );
        for config in [
            config("other", Some("fast.EditingPlugin"), None),
            config("other", None, Some("other.refmap.json")),
        ] {
            let changed = good.with(|l| l.configs[1] = config);
            assert!(changed.refused().contains(companion));
            assert!(changed.counts());
        }
    }

    #[test]
    fn reinstalling_a_selection_rechecks_graph_and_state_answers() {
        let Some(mut launch) = launch() else { return };
        launch.selected = vec![("other/IdleHolder", HOLDER)];
        let mut session = launch.session();
        let ctor = MethodRef {
            owner: crate::runtime::BLOCK_CLASS.into(),
            name: "<init>".into(),
            descriptor: format!("(L{STATE}BlockBehaviour$Properties;)V"),
        };
        let get = MethodRef {
            owner: format!("{STATE}BlockState"),
            name: "getBlock".into(),
            descriptor: "()Lnet/minecraft/world/level/block/Block;".into(),
        };
        let state =
            crate::runtime::game_object::server_value("game/default-block-state/minecraft:stone".into());
        let check = |session: &mut HostSession, expected| {
            let mut ctx = session.enter();
            assert_eq!(ctx.block_hooks(&ctor, &[]).unwrap().graph, expected);
            assert_eq!(ctx.block_state_answer_hooked(&get, &state), expected);
        };
        check(&mut session, false);
        launch.configs[1] = config("other", Some("fast.EditingPlugin"), None);
        session
            .host_mut()
            .install_game_mixins(GameMixins::Selected(Arc::new(launch.judge().0)));
        check(&mut session, true);
        session.host_mut().install_game_mixins(GameMixins::Absent);
        check(&mut session, false);
        session.host_mut().install_game_mixins(GameMixins::Pending);
        check(&mut session, true);
    }

    #[test]
    fn a_config_plugin_that_may_edit_its_targets_counts() {
        let Some(good) = launch() else { return };
        let edit = "fast: the config plugin of fast/HolderMixin may edit its target";
        for (config, why) in [
            (config("fast", Some("fast.EditingPlugin"), None), edit),
            (config("fast", Some("fast.PreEditingPlugin"), None), edit),
            (config("fast", Some("fast.NotThere"), None), edit),
            // The Mixins' own config is not among the ones that were read.
            (config("elsewhere", None, None), edit),
            (None, edit),
            (
                config("fast", Some("fast.Plugin"), Some("x.refmap.json")),
                "fast: the config of fast/HolderMixin names a refmap",
            ),
        ] {
            let changed = good.with(|l| l.configs[0] = config);
            assert_eq!(changed.refused(), why);
            assert!(changed.counts());
        }
        // A second config over the same package (or with no package and a plugin) counts through
        // its own editing plugin.
        for extra in [
            config("fast", Some("fast.EditingPlugin"), None),
            MixinConfig::read("nopkg.mixins.json", br#"{"plugin":"fast.EditingPlugin"}"#),
        ] {
            let second = good.with(|l| l.configs.push(extra));
            assert_eq!(second.refused(), edit);
            assert!(second.counts());
        }

        // The exact bytes of a plugin that does something, read and pinned.
        let pinned = good.with(|l| {
            l.configs[0] = config("fast", Some("fast.EditingPlugin"), None);
            l.pins += &format!(
                "group\tplugin\nplugin\tfast/EditingPlugin\nclass\tfast/EditingPlugin\t{}\ntoken\tfast\n",
                hex(&l.files["fast/EditingPlugin"])
            );
        });
        assert_eq!(pinned.judge().1, Vec::<String>::new());
        assert!(!pinned.counts());
        let changed = pinned.with(|l| l.files.get_mut("fast/EditingPlugin").unwrap().push(0));
        assert_eq!(
            changed.refused(),
            format!("plugin: fast/EditingPlugin is another version; {edit}")
        );
    }

    /// Mixin prepares a class for the first config that names it, and which that is depends on
    /// plugins and priorities: every config over the Mixin's package counts, whether or not it
    /// lists the Mixin (`parent` and late configs come in the same list).
    #[test]
    fn every_config_that_may_own_a_mixin_governs_it() {
        let Some(good) = launch() else { return };
        let edit = "fast: the config plugin of fast/HolderMixin may edit its target";
        let refmap = "fast: the config of fast/HolderMixin names a refmap";
        let own = config("fast", Some("fast.Plugin"), None);
        let second = |c: Option<MixinConfig>| good.with(|l| l.configs.insert(0, c));
        for harmless in [
            own.clone(),
            config("fast", None, None),
            // Not over the Mixin's package, whatever it does.
            config("fas", Some("fast.EditingPlugin"), Some("x.refmap.json")),
            config("fast.sub", Some("fast.EditingPlugin"), None),
            // No package: no Mixins, so nothing its mapper could change.
            MixinConfig::read("nopkg.json", br#"{"refmap":"x.refmap.json"}"#),
            MixinConfig::read("nopkg.json", br#"{"plugin":"fast.Plugin"}"#),
        ] {
            let changed = second(harmless.clone());
            assert_eq!(changed.judge().1, Vec::<String>::new(), "{harmless:?}");
            assert!(!changed.counts());
        }
        for (config, why) in [
            (config("fast", Some("fast.EditingPlugin"), None), edit),
            (config("fast.", Some("fast.EditingPlugin"), None), edit),
            (config("fast", None, Some("mixin.refmap.json")), refmap),
            (None, edit),
        ] {
            let changed = second(config);
            assert_eq!(changed.refused(), why);
            assert!(changed.counts());
        }
        // A config without a package never owns the Mixin, whatever it lists or its plugin
        // returns, so it does not stand in for the one that does.
        for lone in [
            br#"{"plugin":"fast.Plugin"}"#.as_slice(),
            br#"{"mixins":["fast.HolderMixin","fast.DefinitionMixin"]}"#,
            br#"{"package":"","mixins":["fast.HolderMixin","fast.DefinitionMixin"]}"#,
        ] {
            let lone = good.with(|l| l.configs[0] = MixinConfig::read("nopkg.json", lone));
            assert_eq!(lone.refused(), edit);
            assert!(lone.counts());
        }
    }

    /// A class the parent class path supplies is there, and one that is not known is neither there
    /// nor absent.
    #[test]
    fn absent_and_not_known_are_different_answers() {
        let Some(good) = launch() else { return };
        let bystander = good.files["other/Bystander"].clone();
        let parent = good.with(|l| {
            l.parent.insert("fast/Gone".into(), bystander);
        });
        assert_eq!(parent.refused(), "fast: fast/Gone is present");
        assert!(parent.counts());
        for class in ["fast/Gone", "fast/Table"] {
            let unknown = good.with(|l| l.unknown.push(class));
            assert_eq!(unknown.refused(), format!("fast: {class}: two copies"));
            assert!(unknown.counts(), "{class}");
        }
        // The plugin and the class it inherits its empty bodies from.
        let edit = "fast: the config plugin of fast/HolderMixin may edit its target";
        for class in ["fast/Plugin", "fast/BasePlugin"] {
            assert_eq!(good.with(|l| l.unknown.push(class)).refused(), edit);
        }
        let moved = |parent: &str| {
            good.with(|l| {
                let base = l.files.remove("fast/BasePlugin").unwrap();
                l.parent.insert(parent.into(), base);
            })
        };
        assert_eq!(
            moved("fast/BasePlugin").judge().1,
            Vec::<String>::new(),
            "a library's class is the one Fabric runs"
        );
        assert_eq!(moved("elsewhere/BasePlugin").refused(), edit);
    }

    /// A Decaf shim is not the class real Fabric runs: its empty body says nothing.
    #[test]
    fn a_plugin_that_inherits_from_a_shim_may_edit() {
        let sources: &[(&str, &str)] = &[
            (
                "org/objectweb/asm/tree/ClassNode.java",
                "package org.objectweb.asm.tree; public class ClassNode {}",
            ),
            (
                "org/spongepowered/asm/mixin/extensibility/IMixinInfo.java",
                "package org.spongepowered.asm.mixin.extensibility; public interface IMixinInfo {}",
            ),
            (
                "net/fabricmc/fabric/Base.java",
                "package net.fabricmc.fabric; import org.objectweb.asm.tree.ClassNode; import org.spongepowered.asm.mixin.extensibility.IMixinInfo; public class Base { public void preApply(String t, ClassNode c, String m, IMixinInfo i) {} }",
            ),
            (
                "demo/Plugin.java",
                "package demo; public class Plugin extends net.fabricmc.fabric.Base {}",
            ),
        ];
        let Some(files) = javac_release("17", "graph-mixins-shim", sources) else {
            return;
        };
        let answer = |shim: bool| {
            edits_nothing("demo/Plugin", "preApply", &|name| {
                let file = files.get(name)?.clone();
                Some(if shim && name.starts_with("net/") {
                    Supplied::Parent(file)
                } else {
                    Supplied::Mod(file)
                })
            })
        };
        assert!(answer(false));
        assert!(!answer(true));
    }

    /// The pinned code runs on classes outside its mod. Decaf takes a library from the parent
    /// class path and Knot from the first mod that has it, so a mod's copy of one, even of a class
    /// only the library itself uses, may change what the pinned code does.
    #[test]
    fn a_mod_that_replaces_a_class_the_pinned_code_uses_counts() {
        let Some(good) = launch() else { return };
        const LIB: &str = "com/google/common/Lib";
        const BASE: &str = "com/google/common/Base";
        let uses = compiled("fast/Uses");
        assert_eq!(
            class_refs(&uses),
            Some(
                [LIB, "elsewhere/Dep", "fast/Options", "fast/Uses"]
                    .into_iter()
                    .chain(["java/lang/Object"])
                    .map(str::to_owned)
                    .collect()
            )
        );
        assert_eq!(class_refs(&uses[..40]), None);
        let good = good.with(|l| {
            let row = format!("class\tfast/Uses\t{}\ntoken\tfast\n", hex(&uses));
            l.pins = l.pins.replace("token\tfast\n", &row);
            l.files.insert("fast/Uses".into(), uses);
            for class in [LIB, BASE, "elsewhere/Dep"] {
                l.parent.insert(class.into(), compiled(class));
            }
        });
        assert_eq!(good.judge().1, Vec::<String>::new());
        assert!(!good.counts());

        for class in [LIB, "elsewhere/Dep"] {
            let replaced = good.with(|l| {
                let bytes = l.parent.remove(class).unwrap();
                l.files.insert(class.into(), bytes);
            });
            assert_eq!(
                replaced.refused(),
                format!("fast: fast/Uses uses {class}, which a mod supplies")
            );
            assert!(replaced.counts(), "{class}");
            let twice = good.with(|l| l.unknown.push(class));
            assert_eq!(
                twice.refused(),
                format!("fast: fast/Uses uses {class}: two copies")
            );
        }
        // Only `Lib` names `Base`; a multi-release copy is a copy.
        for entry in [
            "com/google/common/Base.class",
            "META-INF/versions/21/com/google/common/Base.class",
        ] {
            let below = good.with(|l| {
                l.shadowed.push((entry, vec![0]));
                l.unknown.push(BASE);
            });
            assert_eq!(below.refused(), format!("fast: {BASE}: two copies"));
            assert!(below.counts());
        }
        // The mod's own unpinned class: one is what the oracle ran, two different ones are not.
        let same = compiled("fast/Options");
        let again = good.with(|l| l.shadowed.push(("fast/Options.class", same)));
        assert_eq!(again.judge().1, Vec::<String>::new());
        let other = good.with(|l| l.shadowed.push(("fast/Options.class", vec![0])));
        assert_eq!(
            other.refused(),
            "fast: fast/Uses uses fast/Options, which two jars supply"
        );
        assert!(other.counts());
    }

    /// A config a mod adds after the graph was judged: earlier answers were given without it.
    #[test]
    fn a_config_added_later_that_may_own_a_judged_mixin_counts_once() {
        let Some(good) = launch() else { return };
        let late = |extra: Option<MixinConfig>| {
            let mut host = StdHost::with_counted_history();
            host.install_game_mixins(GameMixins::Selected(Arc::new(good.judge().0)));
            let mut configs = good.configs.clone();
            assert!(!host.note_graph_configs(&configs));
            configs.reverse();
            assert!(!host.note_graph_configs(&configs), "order says nothing");
            configs.push(extra);
            let noted = host.note_graph_configs(&configs);
            assert_eq!(host.note_graph_configs(&configs), noted);
            let counted = host.unknown_host_call_count();
            assert_eq!(counted, usize::from(noted), "once");
            noted
        };
        assert!(late(config("fast", Some("fast.EditingPlugin"), None)));
        assert!(late(MixinConfig::read("n", br#"{"plugin":"late.Plugin"}"#)));
        assert!(late(None));
        assert!(!late(config("late", Some("late.Plugin"), None)));
        // Mixin's configs could not be read again.
        let mut host = StdHost::with_counted_history();
        host.install_game_mixins(GameMixins::Selected(Arc::new(good.judge().0)));
        assert!(host.note_graph_configs(&[None]));
    }

    /// The plugin rule on its own, for a Mixin nothing else knows: a plugin that edits the graph
    /// class counts the graph even when the Mixin does nothing.
    #[test]
    fn the_plugin_rule_covers_mixins_the_table_does_not_know() {
        let Some(good) = launch() else { return };
        let mut launch = good.with(|l| {
            l.selected = vec![("other/Idle", DEFINITION)];
            l.configs[1] = config("other", Some("fast.Plugin"), None);
        });
        let harmless = |launch: &Launch| {
            let mut host = StdHost::with_counted_history();
            assert!(host.mixin_plugin_edits_harmless("other/Idle"));
            host.install_game_mixins(GameMixins::Pending);
            assert!(!host.mixin_plugin_edits_harmless("other/Idle"));
            assert!(!host.graph_mixin_proven(DEFINITION, "fast/DefinitionMixin"));
            host.install_game_mixins(GameMixins::Selected(Arc::new(launch.judge().0)));
            assert!(!host.mixin_plugin_edits_harmless("other/Unselected"));
            host.mixin_plugin_edits_harmless("other/Idle")
        };
        assert!(harmless(&launch));
        assert!(!launch.counts());
        launch.configs[1] = config("other", Some("fast.EditingPlugin"), None);
        assert!(!harmless(&launch));
        assert!(launch.counts());
        // `getBlock` and `isAir` of a block known by its id read `StateHolder`/`BlockStateBase`/
        // `BlockState` too.
        launch.selected = vec![("other/IdleHolder", HOLDER)];
        assert!(launch.block_answer_counts());
        launch.configs[1] = config("other", Some("fast.Plugin"), None);
        assert!(!launch.block_answer_counts());
        // The property classes a graph is built from.
        launch.selected = vec![("other/OnProperty", PROPERTY)];
        assert!(!launch.counts());
        launch.configs[1] = config("other", Some("fast.EditingPlugin"), None);
        assert!(launch.counts());
    }

    /// MoreCulling's plugin: harmless only while it and every library class it reaches are the
    /// pinned files and the only ones of their names.
    #[test]
    fn a_pinned_plugin_with_library_bodies_is_harmless_only_as_pinned() {
        let Some(good) = launch() else { return };
        const PARTS: [&str; 3] = ["cull/Plugin", "restrict/BasePlugin", "restrict/Cleaner"];
        let unpinned = good.with(|l| {
            l.selected = vec![("other/Idle", DEFINITION)];
            l.configs[1] = config("other", Some("cull.Plugin"), None);
            for class in PARTS {
                l.files.insert(class.into(), compiled(class));
            }
        });
        let harmless = |launch: &Launch| {
            let (selection, refused) = launch.judge();
            (selection.graph.harmless.contains("other/Idle"), refused)
        };
        assert_eq!(harmless(&unpinned), (false, vec![]));
        assert!(unpinned.counts());

        let row = |class: &str| format!("class\t{class}\t{}\n", hex(&compiled(class)));
        let pinned = unpinned.with(|l| {
            l.pins += "group\tcull\nplugin\tcull/Plugin\ntoken\tcull\n";
            l.pins.extend(PARTS.map(row));
        });
        assert_eq!(harmless(&pinned), (true, vec![]));
        assert!(!pinned.counts());

        let refuses = |launch: &Launch, why: String| {
            assert_eq!(harmless(launch), (false, vec![format!("cull: {why}")]));
            assert!(launch.counts(), "{why}");
        };
        for class in PARTS {
            let drifted = pinned.with(|l| l.files.get_mut(class).unwrap().push(0));
            refuses(&drifted, format!("{class} is another version"));
            let twice = pinned.with(|l| l.unknown.push(class));
            refuses(&twice, format!("{class}: two copies"));
        }
        // A library class left out of the pins is not trusted for being the library's.
        for (user, class) in [(PARTS[0], PARTS[1]), (PARTS[1], PARTS[2])] {
            let short = pinned.with(|l| l.pins = l.pins.replace(&row(class), ""));
            refuses(&short, format!("{user} uses {class}, which a mod supplies"));
        }
        // The pin is for this plugin, not for whatever else extends the library's.
        let other = pinned.with(|l| {
            l.configs[1] = config("other", Some("restrict.BasePlugin"), None);
        });
        assert_eq!(harmless(&other), (false, vec![]));
        assert!(other.counts());
    }

    /// ModernFix's shape: a standalone group without `with` rows is proven alone or alongside the
    /// paired group, and counts on a hash mismatch.
    #[test]
    fn a_solo_pinned_mixin_is_proven_alone_or_with_a_paired_group() {
        let Some(good) = launch() else { return };
        let solo_pin = format!(
            "group\tsolo\nrecognise\t{DEFINITION}\tsolo/SoloMixin\nclass\tsolo/SoloMixin\t{}\ntoken\tsolo\n",
            hex(&good.files["solo/SoloMixin"])
        );
        let solo_only = good.with(|l| {
            l.pins += &solo_pin;
            l.selected = vec![("solo/SoloMixin", DEFINITION)];
        });
        assert_eq!(solo_only.judge().0.graph_proven(), 1);
        assert!(!solo_only.counts());
        let combined = good.with(|l| {
            l.pins += &solo_pin;
            l.selected.push(("solo/SoloMixin", DEFINITION));
        });
        assert_eq!(combined.judge().0.graph_proven(), 3);
        assert!(!combined.counts());
        let drifted = solo_only.with(|l| l.files.get_mut("solo/SoloMixin").unwrap().push(0));
        assert_eq!(drifted.refused(), "solo: solo/SoloMixin is another version");
        assert!(drifted.counts());
    }

    /// ferritecore's `FastMapStateHolderMixin` on a click: the proof names `getBlock`, so a proven
    /// Mixin leaves it answered whatever its code reaches. It says nothing about `isAir`.
    #[test]
    fn a_proven_state_mixin_keeps_get_block_and_not_is_air() {
        let Some(good) = launch() else { return };
        const MIXIN: &str = "solo/ReflectingHolder";
        let answers = |l: &Launch| {
            (
                l.block_answer_counts(),
                l.state_answer_counts("isAir", "()Z"),
            )
        };
        let unpinned = good.with(|l| l.selected = vec![(MIXIN, HOLDER)]);
        assert_eq!(unpinned.judge().0.graph_proven(), 0);
        assert_eq!(answers(&unpinned), (true, true));

        let pinned = unpinned.with(|l| {
            l.pins += &format!(
                "group\tholder\nrecognise\t{HOLDER}\t{MIXIN}\nclass\t{MIXIN}\t{}\ntoken\tsolo\n",
                hex(&l.files[MIXIN])
            );
        });
        let (selection, refused) = pinned.judge();
        assert_eq!((selection.graph_proven(), refused), (1, vec![]));
        assert!(!pinned.counts());
        assert_eq!(answers(&pinned), (false, true));

        // Another version, an editing plugin, an incomplete selection, or an unknown Mixin with
        // the same reach beside it: counted again.
        let drifted = pinned.with(|l| l.files.get_mut(MIXIN).unwrap().push(0));
        assert!(drifted.block_answer_counts());
        let edited =
            pinned.with(|l| l.configs[2] = config("solo", Some("fast.EditingPlugin"), None));
        assert!(edited.block_answer_counts());
        let incomplete = pinned.with(|l| l.incomplete = Some(HOLDER));
        assert!(incomplete.block_answer_counts());
        let beside = pinned.with(|l| l.selected.push(("other/ReflectingState", HOLDER)));
        assert_eq!(beside.judge().0.graph_proven(), 1);
        assert!(beside.block_answer_counts());
    }

    /// ModernFix's `PropertyMixin` shape: a constructor handler and an overwrite on a property class
    /// always count without a pin, and the pin vouches for that Mixin's exact file only.
    #[test]
    fn a_pinned_property_mixin_vouches_for_itself_only() {
        let Some(good) = launch() else { return };
        const MIXIN: &str = "solo/PropertyMixin";
        let unpinned = good.with(|l| l.selected = vec![(MIXIN, PROPERTY)]);
        assert_eq!(unpinned.judge().0.graph_proven(), 0);
        assert!(unpinned.counts());

        let pinned = unpinned.with(|l| {
            l.pins += &format!(
                "group\tproperty\nrecognise\t{PROPERTY}\t{MIXIN}\nclass\t{MIXIN}\t{}\ntoken\tsolo\n",
                hex(&l.files[MIXIN])
            );
        });
        let (selection, refused) = pinned.judge();
        assert_eq!((selection.graph_proven(), refused), (1, vec![]));
        assert!(!pinned.counts());
        // It changes no answer, so it does not matter whether it applies for sure.
        let unsure = pinned.with(|l| l.uncertain.push(MIXIN));
        assert_eq!(unsure.judge().0.graph_proven(), 1);

        let drifted = pinned.with(|l| l.files.get_mut(MIXIN).unwrap().push(0));
        assert_eq!(
            drifted.refused(),
            "property: solo/PropertyMixin is another version"
        );
        assert!(drifted.counts());
        // `equals` now asks the other property's `getName`, so a second edit there must count.
        let beside = pinned.with(|l| l.selected.push(("other/PropertyName", PROPERTY)));
        assert_eq!(beside.judge().0.graph_proven(), 1);
        assert!(beside.counts());
        let edited =
            pinned.with(|l| l.configs[2] = config("solo", Some("fast.EditingPlugin"), None));
        assert_eq!(edited.judge().0.graph_proven(), 0);
        assert!(edited.counts());
        let remapped = pinned.with(|l| l.configs[2] = config("solo", None, Some("solo.json")));
        assert_eq!(
            remapped.refused(),
            "property: the config of solo/PropertyMixin names a refmap"
        );
        assert!(remapped.counts());
    }

    #[test]
    #[ignore = "requires the 26.3 ModernFix jar and JDK"]
    fn the_real_property_mixin_keeps_the_graph() {
        use std::io::Read;
        const MIXIN: &str =
            "org/embeddedt/modernfix/common/mixin/perf/model_optimizations/PropertyMixin";
        const STATES: &str = "org/embeddedt/modernfix/common/mixin/perf/state_definition_construct/StateDefinitionMixin";
        let root = std::path::PathBuf::from(std::env::var_os("DECAF_BLOCK_CACHE_JARS").unwrap());
        let jar = std::fs::File::open(root.join("modernfix-5.27.21-build.1.jar")).unwrap();
        let mut zip = zip::ZipArchive::new(jar).unwrap();
        let mut good = launch().unwrap();
        good.pins = TABLE.to_owned();
        good.selected = vec![(MIXIN, PROPERTY)];
        good.configs
            .push(config("org.embeddedt.modernfix.common.mixin", None, None));
        for name in [
            MIXIN,
            STATES,
            "org/embeddedt/modernfix/blockstate/FakeStateMap",
            "org/embeddedt/modernfix/blockstate/FakeStateMap$1",
            "org/embeddedt/modernfix/blockstate/FakeStateMap$2",
            "org/embeddedt/modernfix/blockstate/FakeStateMap$2$1",
        ] {
            let mut bytes = Vec::new();
            zip.by_name(&format!("{name}.class"))
                .unwrap()
                .read_to_end(&mut bytes)
                .unwrap();
            good.files.insert(name.into(), bytes);
        }
        let (selection, refused) = good.judge();
        assert_eq!((selection.graph_proven(), refused), (1, vec![]));
        assert!(!good.counts());
        let both = good.with(|l| l.selected.push((STATES, DEFINITION)));
        let (selection, refused) = both.judge();
        assert_eq!((selection.graph_proven(), refused), (2, vec![]));
        assert!(!both.counts());
        let changed = good.with(|l| l.files.get_mut(MIXIN).unwrap().push(0));
        assert_eq!(
            changed.refused(),
            format!("modernfix-5.27.21-property: {MIXIN} is another version")
        );
        assert!(changed.counts());
    }

    /// Kiwi's `StateDefinitionBuilderMixin` shape: NOT equivalent when applied or uncertain, and
    /// leaves the graph uncounted only when M1's plugin decision declined it for sure.
    #[test]
    fn a_builder_mixin_counts_unless_declined_for_sure() {
        let Some(good) = launch() else { return };
        let applied = good.with(|l| l.selected.push(("other/KiwiBuilderMixin", BUILDER)));
        assert!(applied.counts());
        let uncertain = applied.with(|l| l.uncertain.push("other/KiwiBuilderMixin"));
        assert!(uncertain.counts());
        let declined = good.with(|l| l.declined.push("other/KiwiBuilderMixin"));
        assert!(!declined.counts());
    }

    /// Fabric API's platform-package Mixins (`net/fabricmc/fabric/mixin/*`) stay out of the
    /// interpreted linked class table yet enter `selected_game_mixins` / `mixin_selection` so
    /// `Selection::unlisted` is empty and static block gates inspect them: refreshing
    /// `BlockStateBase.isRandomlyTicking:Z` keeps the state graph, while mutating `owner` or
    /// running under an editing plugin still counts.
    #[test]
    fn platform_package_mixins_are_indexed_and_judged() {
        let Some(good) = launch() else { return };
        const STATE_BASE: &str =
            "net/minecraft/world/level/block/state/BlockBehaviour$BlockStateBase";
        let tick = "net/fabricmc/fabric/mixin/content/StateTickMixin";
        let owner = "net/fabricmc/fabric/mixin/content/StateOwnerMixin";
        let with_tick = good.with(|l| {
            l.configs
                .push(config("net.fabricmc.fabric.mixin.content", None, None));
            l.selected.push((tick, STATE_BASE));
        });
        let mut session = with_tick.session();
        let table = session.host_mut().linked_classes();
        assert!(table.platform_mixin(tick).is_some());
        assert!(table.platform_mixin(owner).is_some());
        let total = table.class_count() + 2;
        assert_eq!(session.host_mut().make_linked_classes_dormant(), total);
        assert_eq!(session.host_mut().make_linked_classes_dormant(), total);
        {
            let ctx = session.enter();
            assert!(!ctx.host().linked_classes().contains_key(tick));
            let selected = ctx.selected_game_mixins();
            assert!(
                selected
                    .get(tick)
                    .is_some_and(|targets| targets.contains(STATE_BASE)),
                "platform Mixin must be listed in selected_game_mixins: {selected:?}"
            );
        }
        assert!(!with_tick.counts(), "isRandomlyTicking:Z is non-graph");

        let with_editing_plugin = with_tick.with(|l| {
            *l.configs.last_mut().unwrap() = config(
                "net.fabricmc.fabric.mixin.content",
                Some("fast.EditingPlugin"),
                None,
            );
        });
        assert!(with_editing_plugin.counts());

        let with_owner = good.with(|l| {
            l.configs
                .push(config("net.fabricmc.fabric.mixin.content", None, None));
            l.selected.push((owner, STATE_BASE));
        });
        assert!(with_owner.counts(), "mutating owner must count");

        // Own added constant initializers in `<init>` keep the graph; `@Shadow` or call `<init>` counts.
        assert!(
            !good
                .with(|l| l.selected.push(("other/OwnInitMixin", STATE_BASE)))
                .counts()
        );
        assert!(
            good.with(|l| l.selected.push(("other/NonUniqueInitMixin", STATE_BASE)))
                .counts()
        );
        assert!(
            good.with(|l| l.selected.push(("other/ShadowInitMixin", STATE_BASE)))
                .counts()
        );
        assert!(
            good.with(|l| l.selected.push(("other/CallInitMixin", STATE_BASE)))
                .counts()
        );

        // Own added static cache in `<clinit>` on `Block` keeps the graph; writing a target static
        // field or placing `<clinit>` on a graph class counts.
        assert!(
            !good
                .with(|l| l
                    .selected
                    .push(("other/BlockStaticCacheMixin", crate::runtime::BLOCK_CLASS)))
                .counts()
        );
        assert!(
            good.with(|l| l
                .selected
                .push(("other/BlockStaticAllocationMixin", crate::runtime::BLOCK_CLASS)))
                .counts()
        );
        assert!(
            good.with(|l| l
                .selected
                .push(("other/BlockStaticWriteMixin", crate::runtime::BLOCK_CLASS)))
                .counts()
        );
        assert!(
            good.with(|l| l.selected.push(("other/StateStaticCacheMixin", DEFINITION)))
                .counts()
        );
    }

    /// The geometry rule opens for a pinned Mixin, for the compared calls only, and for nothing
    /// beside it that is not known.
    #[test]
    fn pinned_shape_mixins_open_only_the_compared_calls() {
        const OPEN: [bool; 5] = [true, true, true, false, true];
        const SHUT: [bool; 5] = [false, false, false, false, true];
        let Some(good) = shape_launch() else { return };
        let (selection, refused) = good.judge();
        assert_eq!((selection.shapes_proven(), refused), (1, vec![]));
        assert_eq!(selection.graph_proven(), 0, "not a state-graph Mixin");
        let open = |launch: &Launch| open_shape_calls(&mut launch.session());
        assert_eq!(open(&good), OPEN);
        // The comparison covers the game with and without it, so a plugin's vote may be unknown.
        let unsure = good.with(|l| l.uncertain.push("fast/ShapesMixin"));
        assert_eq!(open(&unsure), OPEN);
        let accessor = good.with(|l| l.selected.push(("other/ShapeAccess", VOXEL_SHAPE)));
        assert_eq!(open(&accessor), OPEN);
        // Only `Block`'s helpers call `Block.box`.
        let boxed = good.with(|l| l.selected.push(("other/BoxMixin", crate::runtime::BLOCK_CLASS)));
        assert_eq!(open(&boxed), [false, false, true, false, true]);

        for (why, shut) in [
            (
                "another version of the helper",
                good.with(|l| {
                    let bytes = l.files.get_mut("fast/Table").unwrap();
                    let at = bytes.windows(5).position(|w| w == b".java").unwrap();
                    bytes[at + 1] = b'k';
                }),
            ),
            (
                "an unknown Mixin beside it",
                good.with(|l| l.selected.push(("other/ShapesHook", SHAPES))),
            ),
            (
                "an unknown Mixin on Util.make",
                good.with(|l| l.selected.push(("other/MakeMixin", UTIL))),
            ),
            (
                "an editing plugin",
                good.with(|l| l.configs[0] = config("fast", Some("fast.EditingPlugin"), None)),
            ),
            (
                "a refmap",
                good.with(|l| l.configs[0] = config("fast", None, Some("x.refmap.json"))),
            ),
            ("no scan", good.with(|l| l.scanned = false)),
            (
                "an incomplete selection on another shape class",
                good.with(|l| l.incomplete = Some(VOXEL_SHAPE)),
            ),
            (
                "an incomplete selection on Util",
                good.with(|l| l.incomplete = Some(UTIL)),
            ),
        ] {
            assert_eq!(open(&shut), SHUT, "{why}");
        }
    }

    /// The kept shape verdicts answer for the selection they were proved from only: each one
    /// installed later in the same session is judged again, and every closed call is counted.
    #[test]
    fn reinstalling_a_selection_rechecks_shape_answers() {
        use crate::runtime::hotspot_api::Access;
        const OPEN: [bool; 5] = [true, true, true, false, true];
        const SHUT: [bool; 5] = [false, false, false, false, true];
        let Some(good) = shape_launch() else { return };
        let edited = good.with(|l| l.configs[0] = config("fast", Some("fast.EditingPlugin"), None));
        let selected = |launch: &Launch| {
            GameMixins::Selected(Arc::new(launch.judge().0.with_empty_field_stores()))
        };
        let mut session = good.session();
        let check = |session: &mut HostSession, open: [bool; 5], proofs: usize, why: &str| {
            for _ in 0..2 {
                assert_eq!(open_shape_calls(session), open, "{why}");
                let mut ctx = session.enter();
                let before = ctx.host_for_test().unknown_host_call_count();
                let call = shape_method(SHAPES, "box", "(DDDDDD)Shape;");
                let sides = [0.0, 0.0, 0.0, 1.0, 0.5, 1.0].map(Value::Float);
                let _ = ctx.call_member(Access::Static, call, None, &sides);
                let counted = ctx.host_for_test().unknown_host_call_count() - before;
                // Under strict B-W3, Shapes.box reaches fastutil DoubleArrayList (`u`) and always counts.
                assert_eq!(counted, 1, "{why}");
                let kept = &ctx.runtime_for_test().mixin_index.shape_verdicts;
                assert_eq!(kept.proofs(), proofs, "{why}");
            }
        };
        // Both verdicts once, for all calls of all rounds.
        check(&mut session, OPEN, 2, "pinned");
        session.host_mut().install_game_mixins(selected(&edited));
        check(&mut session, SHUT, 4, "an editing plugin");
        session.host_mut().install_game_mixins(selected(&good));
        check(&mut session, OPEN, 6, "pinned again");
        session.host_mut().install_game_mixins(GameMixins::Pending);
        check(&mut session, [false; 5], 6, "pending");
        session.host_mut().install_game_mixins(selected(&good));
        check(&mut session, OPEN, 8, "selected after pending");
        // The launch changes its mind: pending first, then closed for the target it doubts.
        let doubt = LaunchMixinDecisions::parse(&[format!("?\t{SHAPES}")]).unwrap();
        session.follow_launch_mixin_decisions(doubt);
        check(&mut session, [false; 5], 8, "changed decisions");
        session.host_mut().install_game_mixins(selected(&good));
        check(&mut session, SHUT, 10, "an uncertain target");
    }

    /// The runtime's own index can find a plugin the prepared configs do not name. One that may
    /// edit a shape class closes the gate even through a Mixin that only adds accessors.
    #[test]
    fn a_plugin_that_may_edit_a_shape_class_closes_a_proven_gate() {
        let Some(good) = shape_launch() else { return };
        let accessor = good.with(|l| l.selected.push(("other/ShapeAccess", VOXEL_SHAPE)));
        for (plugin, open) in [(None, true), (Some("fast.EditingPlugin"), false)] {
            let launch = accessor.with(|l| l.configs[1] = config("other", plugin, None));
            let (mut selection, refused) = launch.judge();
            assert_eq!((selection.shapes_proven(), refused), (1, vec![]));
            let configs = [
                config("fast", None, None).unwrap(),
                config("other", Some("fast.Missing"), None).unwrap(),
            ];
            let plugins = selection.plugin_configs(&configs, &|_| None);
            let edits = selection.judge_plugins(&plugins, &|_| None, &crate::runtime::PackScan::new([]));
            assert_eq!(edits.len(), 1);
            assert!(selection.is_opaque(VOXEL_SHAPE, "other/ShapeAccess"));
            let mut session = launch.session();
            session
                .host_mut()
                .install_game_mixins(GameMixins::Selected(Arc::new(selection)));
            assert_eq!(open_shape_calls(&mut session)[0], open, "{plugin:?}");
        }
    }

    /// What a pinned shape Mixin lets out: boxes that were in the comparison, with no claim about
    /// their class. The same calls without a Mixin are the control.
    #[test]
    fn a_pinned_shape_mixin_hands_out_only_compared_shapes() {
        use crate::runtime::hotspot_api::Access;
        let Some(pinned) = shape_launch() else { return };
        for (launch, replaced) in [(pinned.with(|l| l.selected.clear()), false), (pinned, true)] {
            let mut session = launch.session();
            let call = shape_method(crate::runtime::BLOCK_CLASS, "box", "(DDDDDD)Shape;");
            let args = [1.0, 0.0, 1.0, 15.0, 14.0, 15.0].map(Value::Float);
            // Under strict B-W3, Block.box reaches fastutil DoubleArrayList (`u`) and counts under
            // GameMixins::Selected; construct the comparison shape directly in the host to test
            // handout/class-replacement checks, then verify Block.box itself counts.
            let shape = crate::runtime::voxel_shape::store_fresh_shape(
                session.host_mut(),
                crate::runtime::voxel_shape::VoxelShapeData::block_box(1.0, 0.0, 1.0, 15.0, 14.0, 15.0)
                    .unwrap(),
            );
            let mut ctx = session.enter();
            assert_eq!(ctx.host_for_test().unknown_host_call_count(), 0);
            let (_, boxes, _) = crate::runtime::voxel_shape_view(ctx.host_for_test(), &shape).unwrap();
            assert_eq!(boxes, [[0.0625, 0.0, 0.0625, 0.9375, 0.875, 0.9375]]);

            // Under GameMixins::Selected, Block.box itself counts because Shapes.create calls
            // fastutil DoubleArrayList (`u` in game_member_runs_26_3.tsv).
            let mut counted = 0usize;
            let gated = ctx.call_member(Access::Static, call.clone(), None, &args);
            counted += 1;
            assert_eq!(ctx.host_for_test().unknown_host_call_count(), counted);
            assert!(
                !gated
                    .as_ref()
                    .is_ok_and(|v| crate::runtime::voxel_shape_view(ctx.host_for_test(), v).is_some())
            );

            // The varargs `Shapes.or` asks this itself: it does not pass `dispatch`.
            let infinite = crate::runtime::voxel_shape::infinity_shape();
            let or = shape_method(SHAPES, "or", "(Shape;[Shape;)Shape;");
            assert!(ctx.shape_handout_open(&or, &shape));
            assert_eq!(ctx.shape_handout_open(&or, &infinite), !replaced);
            // Bytecode the runtime runs itself could ask `Shapes.box(..).isEmpty()`.
            let rt = ctx.runtime_for_test();
            assert_eq!(rt.host_shape_call_blocked(&call, None), replaced);
            // Only the frame `dispatch` opened, and only for the call it makes there.
            assert!(rt.mixin_index.shape_site.is_none());
            let rt = ctx.runtime_mut_for_test();
            for (depth, made, blocked) in [
                (rt.depth, &call, false),
                (rt.depth, &or, replaced),
                (rt.depth + 1, &call, replaced),
            ] {
                rt.mixin_index.shape_site = Some((depth, made.clone()));
                assert_eq!(rt.host_shape_call_blocked(&call, None), blocked);
            }
            rt.mixin_index.shape_site = None;

            assert!(ctx.carrier_instance_of(&shape, VOXEL_SHAPE).unwrap());
            assert_eq!(ctx.host_for_test().unknown_host_call_count(), counted);
            let class = ctx.carrier_instance_of(&shape, ARRAY_VOXEL_SHAPE);
            counted += usize::from(replaced);
            assert_eq!(ctx.host_for_test().unknown_host_call_count(), counted);
            assert!(replaced || class.unwrap());

            // Both x sides are within 1e-7 of the grid point 0.75 and more than 1e-7 apart: no
            // voxel is full. The next box reaches infinity. FerriteCore may turn -0.0 into 0.0.
            // Under strict B-W3, all three calls count and never hand out a shape.
            for sides in [
                [12.0 - 1e-6, 0.0, 0.0, 12.0 + 1e-6, 16.0, 16.0],
                [0.0, 0.0, 0.0, f64::INFINITY, 16.0, 16.0],
                [-0.0, 0.0, 0.0, 15.0, 14.0, 15.0],
            ] {
                let args = sides.map(Value::Float);
                let answer = ctx.call_member(Access::Static, call.clone(), None, &args);
                counted += 1;
                let host = ctx.host_for_test();
                assert_eq!(host.unknown_host_call_count(), counted, "{sides:?}");
                // A counted call may still answer, with a neutral value: never with the shape.
                let shown = answer
                    .as_ref()
                    .is_ok_and(|value| crate::runtime::voxel_shape_view(host, value).is_some());
                assert!(!shown, "{sides:?}: {answer:?}");
            }
        }
    }

    #[test]
    fn the_committed_table_parses_and_an_unknown_row_does_not() {
        let pins = GraphPins::parse(TABLE).expect("the committed table");
        assert_eq!(pins.groups.len(), 11);
        assert_eq!(GraphPins::committed().groups.len(), 11);
        let property: Vec<_> = pins
            .groups
            .iter()
            .filter(|g| g.recognise.iter().any(|(target, _)| target == PROPERTY))
            .collect();
        let [property] = property[..] else {
            panic!("{property:?}")
        };
        assert_eq!(property.name, "modernfix-5.27.21-property");
        assert_eq!((property.recognise.len(), property.classes.len()), (1, 1));
        // This group proves its plugin and no Mixin.
        let culling = pins
            .groups
            .iter()
            .find(|g| g.name == "moreculling-1.9.2-plugin")
            .unwrap();
        let plugin = "ca/fxco/moreculling/config/MixinConfigPlugin";
        assert_eq!(culling.plugin.as_deref(), Some(plugin));
        assert!(culling.recognise.is_empty());
        let library = "me/fallenbreath/conditionalmixin/";
        let (nested, own): (Vec<_>, Vec<_>) =
            culling.classes.keys().partition(|c| c.starts_with(library));
        assert_eq!((nested.len(), own), (17, vec![&plugin.to_owned()]));
        let cache = pins
            .groups
            .iter()
            .find(|g| g.name == "ferritecore-9.0.0-blockstatecache")
            .unwrap();
        assert_eq!(cache.with.len(), 7);
        let (shapes, rest): (Vec<_>, Vec<_>) = pins
            .groups
            .iter()
            .flat_map(|g| &g.recognise)
            .partition(|(target, _)| is_shape_class(target));
        let (version, graph): (Vec<_>, Vec<_>) = rest
            .into_iter()
            .partition(|(target, _)| target == SHARED_CONSTANTS);
        assert_eq!((graph.len(), shapes.len(), version.len()), (5, 16, 1));
        // Only the version proof accepts a refmap, and only by content.
        for group in &pins.groups {
            let version = group.recognise.iter().any(|(t, _)| t == SHARED_CONSTANTS);
            assert_eq!(group.refmaps.len(), usize::from(version), "{}", group.name);
        }
        let hash = "0".repeat(64);
        let group = format!("group\tg\nrecognise\tt\ta/M\nclass\ta/M\t{hash}\ntoken\ta\n");
        assert!(GraphPins::parse(&group).is_some());
        for broken in [
            group.replace("token\ta", "token\ta/"),
            group.replace("a/M", "a.M").replace("token\ta", "token\ta."),
            format!("{group}needs\tmore\n"),
            format!("{group}class\ta/B\tabc\n"),
            format!("{group}refmap\ta.json\n"),
            format!("{group}refmap\ta.json\tabc\n"),
            // Unpinned, or a name the quick look would miss.
            format!("{group}recognise\tt\ta/Other\n"),
            format!("{group}with\tt\ta/Other\n"),
            format!("{group}array-cache\tt\ta/Other\n"),
            format!("{group}plugin\ta/Plugin\n"),
            format!("{group}private\tb/B\n"),
            // Only a group that proves nothing but a plugin may pin a class of another name.
            format!("{group}class\tb/B\t{hash}\n"),
            format!("group\tg\nplugin\tb/P\nclass\tb/P\t{hash}\ntoken\ta\n"),
            "class\ta\tb\n".to_owned(),
        ] {
            assert!(GraphPins::parse(&broken).is_none(), "{broken}");
        }
    }

    #[test]
    fn the_byte_search_finds_what_a_naive_one_does() {
        let hay = b"aabaacaadaabaaabaa";
        for needle in [
            &b"aabaaabaa"[..],
            b"a",
            b"aad",
            b"caa",
            b"dab",
            b"baab",
            b"",
            b"aa",
        ] {
            let naive = needle.is_empty() || hay.windows(needle.len()).any(|w| w == needle);
            assert_eq!(holds(hay, needle), naive, "{needle:?}");
        }
        assert!(!holds(b"ab", b"abc"));
    }

    /// ferritecore returns a new `Integer` from `getValue` above 127, vanilla always the same one.
    /// Every integer property the host answers `getValue` for is inside `Integer`'s cache, so no
    /// answer depends on which of the two ran. The text model has no field for a created one.
    #[test]
    fn captured_integers_stay_inside_the_integer_cache() {
        let mut integers = 0;
        for line in crate::runtime::vanilla_block_state_properties::TABLE.lines() {
            let row: Vec<&str> = line.split('|').collect();
            if row.get(2) != Some(&"integer") {
                continue;
            }
            integers += 1;
            for value in row[3].trim_matches(['[', ']']).split(", ") {
                assert!(
                    (-128..=127).contains(&value.parse::<i32>().unwrap()),
                    "{line}"
                );
            }
        }
        assert!(integers >= 30, "{integers}");
        let created = Value::Host(crate::runtime::HostRef::new(crate::runtime::HostKind::JvmProperty, "1"));
        assert_eq!(StdHost::property_field(&created), None);

        // On a state graph `jvm_block_call` answers `getValue` alone, not its relatives.
        let mut host = StdHost::new();
        let owner = "demo/Age#02";
        let block_ref = crate::runtime::HostRef::new(crate::runtime::HostKind::JarObject, owner);
        let rot = Value::Host(crate::runtime::HostRef::new(
            crate::runtime::HostKind::BlockStateProperty,
            "ROTATION_16",
        ));
        let decl = crate::runtime::hotspot_api::blocks::BlockDeclaration::for_graph_test(
            block_ref.clone(),
            rot.clone(),
        );
        assert!(decl.finish(&mut host, std::slice::from_ref(&rot)));
        let block = Value::Host(block_ref);
        let def = host
            .jvm_block_call(
                &MethodRef {
                    owner: crate::runtime::BLOCK_CLASS.into(),
                    name: "stateDefinition".into(),
                    descriptor: format!("L{DEFINITION};"),
                },
                &block,
                &[],
            )
            .unwrap()
            .unwrap();
        let state = host
            .jvm_block_call(
                &MethodRef {
                    owner: DEFINITION.into(),
                    name: "any".into(),
                    descriptor: format!("()L{HOLDER};"),
                },
                &def,
                &[],
            )
            .unwrap()
            .unwrap();
        for (name, desc, args, answer) in [
            (
                "getValue",
                "(Lnet/minecraft/world/level/block/state/properties/Property;)Ljava/lang/Comparable;",
                vec![rot.clone()],
                Some(Value::Boxed(crate::runtime::Boxed::Integer(0))),
            ),
            (
                "getNullableValue",
                "(Lnet/minecraft/world/level/block/state/properties/Property;)Ljava/lang/Comparable;",
                vec![rot.clone()],
                None,
            ),
            (
                "getOptionalValue",
                "(Lnet/minecraft/world/level/block/state/properties/Property;)Ljava/util/Optional;",
                vec![rot.clone()],
                None,
            ),
            (
                "getValueOrElse",
                "(Lnet/minecraft/world/level/block/state/properties/Property;Ljava/lang/Comparable;)Ljava/lang/Comparable;",
                vec![rot.clone(), Value::Boxed(crate::runtime::Boxed::Integer(0))],
                None,
            ),
        ] {
            let call = MethodRef {
                owner: HOLDER.into(),
                name: name.into(),
                descriptor: desc.into(),
            };
            assert_eq!(
                host.jvm_block_call(&call, &state, &args).unwrap(),
                answer,
                "{name}"
            );
        }
    }
}

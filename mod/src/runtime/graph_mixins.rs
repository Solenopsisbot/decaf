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
//! per call above 127, where vanilla returns one object. The host answers `getValue` only for the
//! captured `BlockStateProperties`, whose largest integer is 25, inside `Integer`'s cache. A
//! `getValue` answer for any other integer property must keep counting above 127 while
//! ferritecore is selected (`captured_integers_stay_inside_the_integer_cache` pins this).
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
//! * No Mixin, selected or not, targets a pinned class.
//! * `keep-method`, `keep-field`: no selected Mixin may change these game members, which the
//!   group's code relies on beyond the graph's own classes.
//! * `absent`: classes a pinned class would act on, had they been there.
//! * The config that lists each Mixin has no refmap, and its plugin's edits are harmless (below).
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
use crate::runtime::game_mixin_gate::{GameMixins, SelectedMixin, Selection, plain_inject};
use crate::runtime::hotspot_api::blocks::sha256::sha256;
use crate::runtime::mixin_handlers::{Point, Role};
use crate::runtime::{ClassFile, MixinConfig, StdHost};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

const TABLE: &str = crate::runtime::vendored_graph_mixins_26_3_tsv::VENDORED_DATA;
const MIXIN: &str = "Lorg/spongepowered/asm/mixin/Mixin;";
/// `IMixinConfigPlugin.preApply` and `postApply`.
const PLUGIN_EDIT: &str = "(Ljava/lang/String;Lorg/objectweb/asm/tree/ClassNode;Ljava/lang/String;Lorg/spongepowered/asm/mixin/extensibility/IMixinInfo;)V";
/// Superclasses a plugin class may have before the walk gives up.
const MAX_SUPERS: usize = 16;

/// One set of Mixins (or one config plugin) proven together, with what the proof needs.
#[derive(Debug, Default, Clone)]
pub struct PinGroup {
    pub name: String,
    /// `(target, mixin)` this group proves.
    pub recognise: Vec<(String, String)>,
    /// `(target, mixin)` that must also be selected.
    pub with: Vec<(String, String)>,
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
}

/// The pinned groups. See the module docs.
#[derive(Debug, Default, Clone)]
pub struct GraphPins {
    pub groups: Vec<PinGroup>,
}

fn digest(hex: &str) -> Option<[u8; 32]> {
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
                _ => return None,
            }
        }
        // What it proves must itself be pinned, and the quick look must see every name.
        let sound = groups.iter().all(|g| {
            !g.token.is_empty()
                && g.recognise
                    .iter()
                    .map(|(_, m)| m)
                    .chain(&g.plugin)
                    .all(|c| g.classes.contains_key(c))
                && g.classes
                    .keys()
                    .chain(&g.private)
                    .all(|n| n.contains(&g.token))
        });
        sound.then_some(Self { groups })
    }
}

/// Whether `haystack` holds `needle` (Horspool). A launch's class files are some 500 MB, and a
/// naive search over them takes longer than the rest of the gate.
fn holds(haystack: &[u8], needle: &[u8]) -> bool {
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
    unread: Option<String>,
}

impl NameScan {
    /// A scan for the groups with a Mixin in `selection`, or `None` when it selects none of them:
    /// the scan reads every class of the launch, so a pack without these mods skips it. A plugin
    /// group needs no scan.
    pub fn wanted(pins: &GraphPins, selection: &Selection) -> Option<Self> {
        let groups: Vec<PinGroup> = pins
            .groups
            .iter()
            .filter(|g| {
                g.recognise
                    .iter()
                    .any(|(target, mixin)| selected(selection, target, mixin))
            })
            .cloned()
            .collect();
        (!groups.is_empty()).then(|| Self {
            groups,
            ..Default::default()
        })
    }

    /// One `.class` entry of a jar, by its entry name.
    pub fn add(&mut self, entry: &str, bytes: &[u8]) {
        let class = entry.strip_suffix(".class").unwrap_or(entry);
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

    /// A jar, or an entry of one, that could not be read.
    pub fn fail(&mut self, why: String) {
        self.unread.get_or_insert(why);
    }

    /// Join another worker's part of the scan.
    pub fn merge(&mut self, other: NameScan) {
        for (group, classes) in other.outsiders {
            self.outsiders.entry(group).or_default().extend(classes);
        }
        if let Some(why) = other.unread {
            self.fail(why);
        }
    }
}

/// What a launch knows, for [`Selection::judge_graph`].
pub struct GraphEvidence<'a> {
    /// Every selected mixin config; `None` for one that could not be read.
    pub configs: &'a [Option<MixinConfig>],
    /// The file of a mod class as the launch would load it, by internal name.
    pub bytes: &'a dyn Fn(&str) -> Option<Vec<u8>>,
    /// Whether real Mixin applies `mixin` to `target` for sure (M1): the selection also lists a
    /// Mixin whose plugin's decision is not known, which the real game may leave out.
    pub certain: &'a dyn Fn(&str, &str) -> bool,
    /// The scan [`NameScan::wanted`] asked for, after every class of every jar.
    pub names: Option<&'a NameScan>,
}

/// What a selection's graph Mixins were proven to be. Empty until [`Selection::judge_graph`].
#[derive(Debug, Default)]
pub struct GraphVerdicts {
    /// `(target, mixin)` that leave every graph answer as it was.
    proven: BTreeSet<(String, String)>,
    /// Selected Mixins whose config plugin edits no class.
    harmless: BTreeSet<String>,
}

fn selected(selection: &Selection, target: &str, mixin: &str) -> bool {
    selection
        .on(target)
        .iter()
        .any(|m| m.summary.mixin == mixin)
}

/// Whether a selected Mixin leaves a static method of its target, or a static field the target
/// stores once in `<clinit>`, as vanilla has it. Stricter than `game_mixin_gate`'s gates, which
/// answer for a field only with its dataflow pinned.
fn keeps(m: &SelectedMixin, name: &str, field: bool) -> bool {
    let s = &m.summary;
    s.opaque.is_none()
        && !(field && s.mutable.iter().any(|(n, _)| n == name))
        && s.members.iter().all(|member| {
            let selects = |wanted: &str| member.selectors.iter().any(|s| s.may_select(wanted));
            let effects = &member.effects;
            // A field read could be an array read, which is as good as a write.
            let touches = field
                && (effects.reflective()
                    || effects
                        .reads
                        .iter()
                        .chain(&effects.writes)
                        .any(|f| f.name == name));
            match &member.role {
                Role::Shadow => true,
                Role::Accessor => !(field && selects(name)),
                Role::Invoker => true,
                // Code of the Mixin's own merged into `<clinit>`.
                Role::StaticInitializer => !touches,
                Role::Injector(kind) if field && selects("<clinit>") => {
                    // After the last store, and unable to change a value on its way to one.
                    plain_inject(member, kind)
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

/// Whether `plugin`'s `method` is a bare `return`, in the first class that declares it.
fn edits_nothing(plugin: &str, method: &str, bytes: &dyn Fn(&str) -> Option<Vec<u8>>) -> bool {
    let mut class = plugin.to_owned();
    for _ in 0..MAX_SUPERS {
        let Some(file) = bytes(&class).and_then(|b| ClassFile::parse(&b).ok()) else {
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
        // The pinned facts every group needs, whatever it proves.
        let pinned = |group: &PinGroup| -> Result<(), String> {
            for (class, hash) in &group.classes {
                match (evidence.bytes)(class) {
                    Some(bytes) if sha256(&bytes) == *hash => {}
                    Some(_) => return Err(format!("{class} is another version")),
                    None => return Err(format!("{class} is missing")),
                }
            }
            for class in &group.absent {
                if (evidence.bytes)(class).is_some() || mixins.contains(class) {
                    return Err(format!("{class} is present"));
                }
            }
            Ok(())
        };

        // Config plugins. One verdict per plugin class; the answer is the same for all its Mixins.
        let mut plugins: BTreeMap<&str, bool> = BTreeMap::new();
        let mut harmless = BTreeSet::new();
        let mut remapped = BTreeSet::new();
        let configs: Option<Vec<&MixinConfig>> =
            evidence.configs.iter().map(Option::as_ref).collect();
        for mixin in &mixins {
            // Without every config, one of the unread ones could govern any Mixin.
            let Some(configs) = &configs else { break };
            let binary = mixin.replace('/', ".");
            let mut governed = false;
            let mut kept = true;
            for config in configs {
                let within = match config.package.as_deref() {
                    Some(package) => binary
                        .strip_prefix(package.trim_end_matches('.'))
                        .is_some_and(|rest| rest.starts_with('.')),
                    // A config without a package may list the Mixin directly, or its plugin's
                    // `getMixins` may return any class name.
                    None => {
                        config.plugin.is_some()
                            || config
                                .mixins
                                .iter()
                                .chain(&config.client)
                                .chain(&config.server)
                                .any(|listed| listed == &binary)
                    }
                };
                if !within {
                    continue;
                }
                governed = true;
                if config.refmap.is_some() {
                    remapped.insert(mixin.to_owned());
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
                for (_, mixin) in &here {
                    if !harmless.contains(mixin) {
                        return Err(format!("the config plugin of {mixin} may edit its target"));
                    }
                    if remapped.contains(mixin) {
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
                for (class, why) in names.outsiders.get(&group.name).into_iter().flatten() {
                    let read = group.readers.get(class).is_some_and(|hash| {
                        (evidence.bytes)(class).is_some_and(|b| sha256(&b) == *hash)
                    });
                    if !read {
                        return Err(format!("{class} {why}"));
                    }
                }
                for (keep, field) in [(&group.keep_methods, false), (&group.keep_fields, true)] {
                    for (owner, name) in keep {
                        if let Some(m) = self.on(owner).iter().find(|m| !keeps(m, name, field)) {
                            return Err(format!("{} may change {owner}.{name}", m.summary.mixin));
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
        self.graph = GraphVerdicts { proven, harmless };
        refused
    }

    /// How many `(target, mixin)` pairs [`Self::judge_graph`] proved.
    pub fn graph_proven(&self) -> usize {
        self.graph.proven.len()
    }
}

impl StdHost {
    /// Whether `mixin`, woven into `target` as this launch would, is proven to leave every
    /// state-graph answer as vanilla gives it. False without a judged selection.
    pub(crate) fn graph_mixin_proven(&self, target: &str, mixin: &str) -> bool {
        matches!(self.game_mixins(), GameMixins::Selected(s)
            if s.graph.proven.iter().any(|(t, m)| t == target && m == mixin))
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::hotspot_api::{HostSession, Routes};
    use crate::runtime::mixin_handlers::testing::javac_release;
    use crate::runtime::{LaunchMixinDecisions, MethodRef, NativeJar, Value};
    use std::sync::Arc;

    const STATE: &str = "net/minecraft/world/level/block/state/";
    const HOLDER: &str = "net/minecraft/world/level/block/state/StateHolder";
    const DEFINITION: &str = "net/minecraft/world/level/block/state/StateDefinition";
    const BUILDER: &str = "net/minecraft/world/level/block/state/StateDefinition$Builder";
    const PROPERTY: &str = "net/minecraft/world/level/block/state/properties/Property";
    const MTH: &str = "net/minecraft/util/Mth";

    /// ferritecore's shape in small: two Mixins that rewrite the methods the graph is built by, a
    /// helper both use, a config plugin whose empty bodies are inherited, and classes of other
    /// mods that do or do not touch them. Everything under `net/` and `org/` stays out of the jar.
    const SOURCES: &[(&str, &str)] = &[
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
            "package org.objectweb.asm.tree; public class ClassNode { public int access; }",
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
        // modernfix's shape: one standalone Mixin on StateDefinition, valid alone or with fast.
        (
            "solo/SoloMixin.java",
            "package solo; import org.spongepowered.asm.mixin.injection.*; import org.spongepowered.asm.mixin.injection.callback.CallbackInfo; import net.minecraft.world.level.block.state.StateDefinition; @org.spongepowered.asm.mixin.Mixin(StateDefinition.class) public abstract class SoloMixin { @Inject(method = \"createMultiPropertyStates\", at = @At(\"HEAD\")) private void solo(CallbackInfo ci) {} }",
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
            "other/IdleHolder.java",
            "package other; @org.spongepowered.asm.mixin.Mixin(net.minecraft.world.level.block.state.StateHolder.class) public abstract class IdleHolder {}",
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
            "package other; import org.spongepowered.asm.mixin.*; import net.minecraft.world.level.block.state.BlockBehaviour; @Mixin(BlockBehaviour.BlockStateBase.class) public abstract class OwnInitMixin { private int flags = -1; private Object cache = null; }",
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
            "package other; import org.spongepowered.asm.mixin.*; import net.minecraft.world.level.block.Block; @Mixin(Block.class) public abstract class BlockStaticCacheMixin { private static final Object CACHE = new Object(); }",
        ),
        (
            "other/BlockStaticWriteMixin.java",
            "package other; import org.spongepowered.asm.mixin.*; import net.minecraft.world.level.block.Block; @Mixin(Block.class) public abstract class BlockStaticWriteMixin { @Shadow public static int GAME_STATIC; static { GAME_STATIC = 1; } }",
        ),
        (
            "other/StateStaticCacheMixin.java",
            "package other; import org.spongepowered.asm.mixin.*; import net.minecraft.world.level.block.state.StateDefinition; @Mixin(StateDefinition.class) public abstract class StateStaticCacheMixin { private static final Object CACHE = new Object(); }",
        ),
    ];

    fn hex(bytes: &[u8]) -> String {
        sha256(bytes).iter().map(|b| format!("{b:02x}")).collect()
    }

    /// One launch: its class files, its config, what Mixin selected and the pins it is judged by.
    #[derive(Clone)]
    struct Launch {
        files: BTreeMap<String, Vec<u8>>,
        configs: Vec<Option<MixinConfig>>,
        /// `(mixin, target)`
        selected: Vec<(&'static str, &'static str)>,
        pins: String,
        /// The Mixins whose plugin's decision is not known.
        uncertain: Vec<&'static str>,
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
        let mut files = javac_release("17", "graph-mixins", SOURCES)?;
        files.retain(|name, _| {
            name.starts_with("fast/")
                || name.starts_with("solo/")
                || name.starts_with("other/")
                || name.starts_with("net/fabricmc/fabric/mixin/content/")
        });
        for name in ["other/Names", "other/Reflects", "other/OnPinned"] {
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
            configs: vec![
                config("fast", Some("fast.Plugin"), None),
                config("other", None, None),
                config("solo", None, None),
            ],
            selected: vec![
                ("fast/HolderMixin", HOLDER),
                ("fast/DefinitionMixin", DEFINITION),
            ],
            pins,
            uncertain: vec![],
            declined: vec![],
            scanned: true,
            unread: None,
        })
    }

    fn compiled(name: &str) -> Vec<u8> {
        javac_release("17", "graph-mixins-extra", SOURCES).unwrap()[name].clone()
    }

    impl Launch {
        fn judge(&self) -> (Selection, Vec<String>) {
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
            let pins = GraphPins::parse(&self.pins).unwrap();
            let mut names = NameScan::wanted(&pins, &selection).filter(|_| self.scanned);
            if let Some(names) = &mut names {
                for (name, bytes) in &self.files {
                    names.add(&format!("{name}.class"), bytes);
                }
                if let Some(why) = self.unread {
                    names.fail(why.into());
                }
            }
            let refused = selection.judge_graph(
                &pins,
                &GraphEvidence {
                    configs: &self.configs,
                    bytes: &|name| self.files.get(name).cloned(),
                    certain: &|_, mixin| !self.uncertain.contains(&mixin),
                    names: names.as_ref(),
                },
            );
            (selection, refused)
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
            for package in ["fast", "solo", "other", "net/fabricmc/fabric/mixin/content"] {
                let mixins: Vec<&str> = self
                    .selected
                    .iter()
                    .map(|(m, _)| *m)
                    .chain(self.declined.iter().copied())
                    .filter_map(|m| m.strip_prefix(package)?.strip_prefix('/'))
                    .collect();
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
            let mut host = StdHost::with_counted_history();
            host.link_jar("m", &linked).unwrap();
            host.install_game_mixins(GameMixins::Selected(Arc::new(self.judge().0)));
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
            session.follow_launch_mixin_decisions(LaunchMixinDecisions::parse(&decisions).unwrap());
            session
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
            let mut session = self.session();
            let get_block = MethodRef {
                owner: format!("{STATE}BlockState"),
                name: "getBlock".into(),
                descriptor: "()Lnet/minecraft/world/level/block/Block;".into(),
            };
            let state = "game/default-block-state/minecraft:stone";
            let state = crate::runtime::game_object::server_value(state.into());
            session
                .enter()
                .block_state_answer_hooked(&get_block, &state)
        }

        fn with(&self, change: impl FnOnce(&mut Self)) -> Self {
            let mut launch = self.clone();
            change(&mut launch);
            launch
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
                .push(("other/BlockStaticWriteMixin", crate::runtime::BLOCK_CLASS)))
                .counts()
        );
        assert!(
            good.with(|l| l.selected.push(("other/StateStaticCacheMixin", DEFINITION)))
                .counts()
        );
    }

    #[test]
    fn the_committed_table_parses_and_an_unknown_row_does_not() {
        let pins = GraphPins::parse(TABLE).expect("the committed table");
        assert_eq!(pins.groups.len(), 4);
        assert_eq!(GraphPins::committed().groups.len(), 4);
        let recognised: usize = pins.groups.iter().map(|g| g.recognise.len()).sum();
        assert_eq!(recognised, 4);
        let hash = "0".repeat(64);
        let group = format!("group\tg\nrecognise\tt\ta/M\nclass\ta/M\t{hash}\ntoken\ta/\n");
        assert!(GraphPins::parse(&group).is_some());
        for broken in [
            format!("{group}needs\tmore\n"),
            format!("{group}class\ta/B\tabc\n"),
            // Unpinned, or a name the quick look would miss.
            format!("{group}recognise\tt\ta/Other\n"),
            format!("{group}plugin\ta/Plugin\n"),
            format!("{group}private\tb/Table\n"),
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
    /// The host's `getValue` family answers for captured properties only, all inside `Integer`'s
    /// cache, so no answer depends on which of the two ran. A property a mod created gets none.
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

        // Neither `getValue` nor its relatives are answered by `jvm_block_call` on a state graph.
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
        for (name, desc, args) in [
            (
                "getValue",
                "(Lnet/minecraft/world/level/block/state/properties/Property;)Ljava/lang/Comparable;",
                vec![rot.clone()],
            ),
            (
                "getNullableValue",
                "(Lnet/minecraft/world/level/block/state/properties/Property;)Ljava/lang/Comparable;",
                vec![rot.clone()],
            ),
            (
                "getOptionalValue",
                "(Lnet/minecraft/world/level/block/state/properties/Property;)Ljava/util/Optional;",
                vec![rot.clone()],
            ),
            (
                "getValueOrElse",
                "(Lnet/minecraft/world/level/block/state/properties/Property;Ljava/lang/Comparable;)Ljava/lang/Comparable;",
                vec![rot.clone(), Value::Boxed(crate::runtime::Boxed::Integer(0))],
            ),
        ] {
            let call = MethodRef {
                owner: HOLDER.into(),
                name: name.into(),
                descriptor: desc.into(),
            };
            assert_eq!(
                host.jvm_block_call(&call, &state, &args).unwrap(),
                None,
                "{name}"
            );
        }
    }
}

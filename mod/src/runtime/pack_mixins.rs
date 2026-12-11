//! Which of a pack's mixins the interpreter may run: an allow-list, checked once per pack launch,
//! before any Java runs (r20fix, review20 F1-F7, F12, F14).
//!
//! The interpreter applies no mixin to a mod class. Mixins into game classes go to the hook tier
//! (`game_hooks.rs`, `interface_mixins.rs`), which binds what it models and counts the rest; a
//! mod class runs its own bytecode, unwoven. Round 20 tried to count the mod-class targets it
//! could find at their first initialization. That was a deny-list, and review20 found seven ways
//! past it (a third jar linking the target, a plugin vetoing in single-jar isolation, an
//! undecidable plugin, nested jars, member-only mixins that are not merged, inherited injectors,
//! refmap targets), each a run that ended `ran-clean` with the unwoven answer.
//!
//! So the rule is inverted. A pack's interpreter launch runs a mixin only when every target it
//! names resolves exactly to a Minecraft 26.3 class ([`game_class`], the release shim facts'
//! class list) that no jar of the pack defines. Anything else is an *unapplied* mixin
//! ([`UnappliedMixin`]):
//!
//! - a target that is not a Minecraft 26.3 class: a mod class, a library class, a Fabric API
//!   class, a class of a nested jar, a class the game does not have;
//! - a string target the interpreter cannot read, or one the config's refmap may remap (a
//!   declared refmap that maps it, or that no jar of the pack holds in readable form);
//! - a mixin class the pack does not have, or one with no `@Mixin` or no target;
//! - a mixin whose superclass is a pack class: allowed only when that superclass is a mixin that
//!   passes this same check (and so on up its chain), since Mixin applies an inherited injector
//!   to the subclass's targets.
//!
//! Every config of every jar on this side is read, nested (JiJ) jars' included, and every mixin
//! it lists. A config plugin is never consulted: `shouldApplyMixin` cannot remove a mixin from the
//! check, and its `getMixins()` companions are bounded instead of run: Mixin prefixes each name
//! the plugin returns with the config's package, so every `@Mixin` class of that package in the
//! pack is checked, inheriting the config's `required` flag (F12). A config with a plugin and no
//! package, or one the interpreter cannot read, is unapplied as a whole (an unreadable one is
//! counted: Mixin skips a config it cannot read, so it never refuses the game).
//!
//! What the launcher does with the answer ([`PackMixins`]): a `required` config's unapplied mixin
//! refuses the whole pack's interpreter launch (the game never starts without it); any other is
//! counted on every jar's host (`<mixin config>` on the mixin class), so no jar of the pack ends
//! `ran-clean`. `mod/src/content.rs` and `mod/src/client.rs` call it for the pack, and the
//! `--parity-facts` CLI for the jar and its `--link`ed jars. Nothing else does: HotSpot
//! (`decaf-hotspot`) runs the real Mixin and never calls this.

use super::*;

/// Minecraft 26.3's own classes, from the release shim facts (`game_classes_26_3.txt`).
const GAME_CLASSES: &str = crate::runtime::vendored_game_classes_26_3_txt::VENDORED_DATA;

/// Superclass links the check follows before it gives up on a mixin (a cycle, or a chain no
/// real mod has).
const MAX_SUPER_CHAIN: usize = 64;

/// Whether `class` (internal name) is one of Minecraft 26.3's own classes, nested and
/// anonymous classes included: the classes the interpreter's hook tier may stand for.
pub(crate) fn game_class(class: &str) -> bool {
    static PACKAGES: std::sync::OnceLock<BTreeMap<&'static str, Vec<&'static str>>> =
        std::sync::OnceLock::new();
    let packages = PACKAGES.get_or_init(|| {
        GAME_CLASSES
            .lines()
            .filter(|line| !line.is_empty() && !line.starts_with('#'))
            .filter_map(|line| line.split_once('\t'))
            .map(|(package, classes)| (package, classes.split(',').collect()))
            .collect()
    });
    let Some((package, name)) = class.rsplit_once('/') else {
        return false;
    };
    packages
        .get(package)
        .is_some_and(|names| names.binary_search(&name).is_ok())
}

/// One mixin of the pack the interpreter cannot run as the game would.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnappliedMixin {
    /// The Mixin config that brings it (its resource path in its jar).
    pub config: String,
    /// The mixin class, internal name; the config's own path when the config as a whole is
    /// unapplied (unreadable, or a plugin with no package).
    pub mixin: String,
    /// The config's `required` flag: a required config's failure stops the game.
    pub required: bool,
    /// Why, for the refusal or the log.
    pub why: String,
}

/// The pack's unapplied mixins ([`check_pack_mixins`]), in jar and config order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PackMixins {
    pub unapplied: Vec<UnappliedMixin>,
}

impl PackMixins {
    /// The pack's interpreter launch refusal: a `required` config has an unapplied mixin, and
    /// the game never starts without it.
    pub fn refusal(&self) -> Option<String> {
        let first = self.unapplied.iter().find(|mixin| mixin.required)?;
        let others = self.unapplied.iter().filter(|mixin| mixin.required).count() - 1;
        let more = if others > 0 {
            format!(" (and {others} more)")
        } else {
            String::new()
        };
        Some(format!(
            "required Mixin config {}: {} {}{more}; the interpreter runs only mixins into Minecraft 26.3 classes, and the game never starts without a required config's mixin",
            first.config,
            first.mixin.replace('/', "."),
            first.why,
        ))
    }

    /// The counted calls each jar's host records for the unapplied mixins of configs that are
    /// not `required`: `<mixin config>` on the mixin class, once each.
    pub fn counted_calls(&self) -> Vec<MethodRef> {
        let mut calls: Vec<MethodRef> = Vec::new();
        for mixin in self.unapplied.iter().filter(|mixin| !mixin.required) {
            let call = MethodRef {
                owner: mixin.mixin.clone(),
                name: format!("<mixin {}>", mixin.config),
                descriptor: "()V".to_owned(),
            };
            if !calls.contains(&call) {
                calls.push(call);
            }
        }
        calls
    }

    /// Count the unapplied mixins on one jar's host ([`Self::counted_calls`]), before its Java
    /// runs. A host that refuses an unknown call refuses here.
    pub fn count_on(&self, host: &mut StdHost) -> Result<(), NativeError> {
        for call in self.counted_calls() {
            host.unknown_operand_call(&call)?;
        }
        Ok(())
    }
}

/// The unapplied mixins of the pack `jars` (each top-level jar of one launch; their nested jars
/// are read here) on `side`. See the module docs.
pub fn check_pack_mixins(jars: &[&NativeJar], side: MixinSide) -> PackMixins {
    let side_name = match side {
        MixinSide::Client => "CLIENT",
        MixinSide::Server => "SERVER",
    };
    // Every jar the pack loads classes from: the top-level jars and every nested jar each one
    // declares on this side, at any depth (`nested_jars.rs`), before any version selection: a
    // copy the selection drops brings the same classes and configs as the one it keeps, or more.
    let nested: Vec<NativeJar> = jars
        .iter()
        .flat_map(|jar| nested_jars::candidates_for_side(jar, side_name))
        .map(|candidate| candidate.jar)
        .collect();
    let pack = Pack {
        jars: jars.iter().copied().chain(nested.iter()).collect(),
        mixin_classes: std::cell::OnceCell::new(),
    };
    let mut unapplied = Vec::new();
    for jar in &pack.jars {
        for (path, why) in &jar.cached_mixin_config_scan().1 {
            unapplied.push(UnappliedMixin {
                config: path.clone(),
                mixin: path.clone(),
                // Mixin itself logs a config it cannot read and goes on without it
                // (`Mixins.createConfiguration` catches `Exception`, sponge-mixin 0.17.4), so its
                // `required` flag never stops the game; but this reader may be stricter than
                // Mixin's, so whatever the config would apply is unknown: counted.
                required: false,
                why: format!("cannot be read: {why}"),
            });
        }
        let sides = jar.cached_mixin_config_sides_arc();
        for config in jar.cached_mixin_configs_arc().iter() {
            if sides.get(&config.path).is_some_and(|only| *only != side) {
                continue;
            }
            let unapplied_mixin = |mixin: &str, why: String| UnappliedMixin {
                config: config.path.clone(),
                mixin: mixin.to_owned(),
                required: config.required,
                why,
            };
            let on_side = match side {
                MixinSide::Client => &config.client,
                MixinSide::Server => &config.server,
            };
            let mut mixins: Vec<String> = config
                .mixins
                .iter()
                .chain(on_side)
                .map(|name| name.replace('.', "/"))
                .collect();
            if config.plugin.is_some() {
                // `getMixins()` is not run: every `@Mixin` class it could name is checked.
                match config.package.as_deref().map(|p| p.trim_end_matches('.')) {
                    Some(package) if !package.is_empty() => {
                        let prefix = format!("{}/", package.replace('.', "/"));
                        mixins.extend(
                            pack.mixin_classes()
                                .iter()
                                .filter(|name| name.starts_with(&prefix))
                                .cloned(),
                        );
                    }
                    _ => unapplied.push(unapplied_mixin(
                        &config.path,
                        "declares a config plugin but no package, so the mixins its getMixins() may add are unbounded".to_owned(),
                    )),
                }
            }
            let mut seen = BTreeSet::new();
            mixins.retain(|mixin| seen.insert(mixin.clone()));
            let refmap = config
                .refmap
                .as_deref()
                .map(|name| Refmap::read(jar, &pack, name));
            for mixin in mixins {
                if let Some(why) = pack.problem(&mixin, refmap.as_ref(), 0) {
                    unapplied.push(unapplied_mixin(&mixin, why));
                }
            }
        }
    }
    PackMixins { unapplied }
}

/// The jars of one pack launch, nested ones included.
struct Pack<'a> {
    jars: Vec<&'a NativeJar>,
    /// Every `@Mixin` class of the pack, for a config plugin's possible companions.
    mixin_classes: std::cell::OnceCell<Vec<String>>,
}

impl Pack<'_> {
    /// The class `name` as the pack's class path holds it (the first jar that defines it).
    fn class(&self, name: &str) -> Option<&ClassFile> {
        self.jars.iter().find_map(|jar| jar.classes.get(name))
    }

    fn defines(&self, name: &str) -> bool {
        self.jars.iter().any(|jar| jar.contains_class(name))
    }

    fn mixin_classes(&self) -> &[String] {
        self.mixin_classes.get_or_init(|| {
            self.jars
                .iter()
                .flat_map(|jar| jar.classes.annotated(MIXIN_ANNOTATION_DESCRIPTOR))
                .map(|class| class.name.clone())
                .collect()
        })
    }

    /// Why mixin class `mixin` is not one the interpreter may run, or `None` when every target
    /// it names is a Minecraft 26.3 class no pack jar defines, and so is every target of each
    /// mixin it extends. `depth` is how far up a mixin's superclass chain this is.
    fn problem(&self, mixin: &str, refmap: Option<&Refmap>, depth: usize) -> Option<String> {
        if depth > MAX_SUPER_CHAIN {
            return Some("has a mixin superclass chain longer than the check follows".to_owned());
        }
        let Some(class) = self.class(mixin) else {
            return Some("is not a class of the pack".to_owned());
        };
        let Some(annotation) = class
            .annotations
            .iter()
            .find(|annotation| annotation.descriptor == MIXIN_ANNOTATION_DESCRIPTOR)
        else {
            return Some("has no @Mixin annotation".to_owned());
        };
        let mut targets = Vec::new();
        if let Some(value) = annotation.values.get("value") {
            for item in flatten(value) {
                let AnnotationValue::String(descriptor) = item else {
                    return Some("names a target the interpreter cannot read".to_owned());
                };
                let descriptor = descriptor.to_string();
                match annotation_class_owner(&descriptor) {
                    Some(owner) => targets.push(owner),
                    None => return Some(format!("names target {descriptor}, not a class")),
                }
            }
        }
        if let Some(value) = annotation.values.get("targets") {
            for item in flatten(value) {
                let AnnotationValue::String(raw) = item else {
                    return Some("names a target the interpreter cannot read".to_owned());
                };
                let raw = raw.to_string();
                if let Some(why) = refmap.and_then(|refmap| refmap.remaps(mixin, &raw)) {
                    return Some(format!("names target \"{raw}\", {why}"));
                }
                match mixin_target_string_owner(&raw) {
                    Some(owner) => targets.push(owner),
                    None => return Some(format!("names target \"{raw}\", not a class name")),
                }
            }
        }
        if targets.is_empty() {
            return Some("names no target".to_owned());
        }
        for target in &targets {
            if !game_class(target) {
                return Some(format!(
                    "targets {}, not a Minecraft 26.3 class",
                    target.replace('/', ".")
                ));
            }
            if self.defines(target) {
                return Some(format!(
                    "targets {}, a class a jar of the pack defines",
                    target.replace('/', ".")
                ));
            }
        }
        // An inherited injector applies to this mixin's targets: a pack superclass must be a
        // mixin that passes the check itself. A superclass the pack does not define is a game or
        // JDK class (the target's own superclass), where the chain ends.
        let parent = class.super_name.as_str();
        if !parent.is_empty() && self.defines(parent) {
            let is_mixin = self.class(parent).is_some_and(|file| {
                file.annotations
                    .iter()
                    .any(|annotation| annotation.descriptor == MIXIN_ANNOTATION_DESCRIPTOR)
            });
            if !is_mixin {
                return Some(format!(
                    "extends {}, a pack class that is not a mixin",
                    parent.replace('/', ".")
                ));
            }
            if let Some(why) = self.problem(parent, refmap, depth + 1) {
                return Some(format!(
                    "extends mixin {}, which {why}",
                    parent.replace('/', ".")
                ));
            }
        }
        None
    }
}

/// An annotation element's items: an array's, or the value itself.
fn flatten(value: &AnnotationValue) -> Vec<&AnnotationValue> {
    match value {
        AnnotationValue::Array(items) => items.iter().flat_map(flatten).collect(),
        other => vec![other],
    }
}

/// A config's refmap, as Mixin's `ReferenceMapper` would read it for a `@Mixin` string target.
enum Refmap {
    /// The JSON, from the config's jar or else the first pack jar that holds it (Mixin reads it
    /// through the class loader).
    Read(String, serde_json::Value),
    /// No jar of the pack holds it in readable JSON.
    Unreadable(String),
}

impl Refmap {
    fn read(jar: &NativeJar, pack: &Pack<'_>, name: &str) -> Self {
        let bytes = std::iter::once(jar)
            .chain(pack.jars.iter().copied())
            .find_map(|jar| {
                jar.resource_bytes
                    .get(name)
                    .map(|bytes| bytes.transient().into_owned())
            });
        match bytes.and_then(|bytes| serde_json::from_slice(&bytes).ok()) {
            Some(json) => Self::Read(name.to_owned(), json),
            None => Self::Unreadable(name.to_owned()),
        }
    }

    /// Why string target `raw` of mixin `mixin` may not be the class it names: the refmap maps
    /// it (`mappings`, or any `data` context: which one Mixin picks depends on the environment),
    /// or the refmap cannot be read.
    fn remaps(&self, mixin: &str, raw: &str) -> Option<String> {
        match self {
            Self::Unreadable(name) => Some(format!(
                "and its config's refmap {name} cannot be read, so the class it names is unknown"
            )),
            Self::Read(name, json) => {
                let maps = |section: &serde_json::Value| {
                    section
                        .get(mixin)
                        .and_then(|entries| entries.get(raw))
                        .is_some()
                };
                let mapped = json.get("mappings").is_some_and(maps)
                    || json
                        .get("data")
                        .and_then(serde_json::Value::as_object)
                        .is_some_and(|contexts| contexts.values().any(maps));
                mapped.then(|| format!("which refmap {name} remaps"))
            }
        }
    }
}

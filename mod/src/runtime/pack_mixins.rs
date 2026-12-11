//! The interpreter runs no pack that has Mixin in it (r20fix2).
//!
//! **Why.** The interpreter cannot apply Mixin. Its hook tier binds a few game-class
//! injectors and counts the rest; a mod class runs its own bytecode, unwoven. A pack whose
//! mixins change what a mod's code answers would therefore run with the unwoven answer, and a
//! run that ends `ran-clean` with the wrong answer is the one outcome the honesty rule forbids.
//! Rounds 20 and r20fix tried to find out *which* mixins matter: first a deny-list of mod-class
//! targets, then an allow-list of Minecraft 26.3 targets. Both kept leaking (default refmaps,
//! `"parent"` configs, `Mixins.addConfiguration` from a `preLaunch` entrypoint or a config
//! plugin, duplicate `environment` entries, configs Decaf's parser reads differently from
//! Mixin's Gson, nested jars past the read caps). Mixin has too many ways in for a frozen
//! engine to model them one by one, so this module does not try: it refuses the whole pack.
//!
//! **The rule.** [`pack_mixin_refusal`] reads every jar of the pack, and every jar nested in
//! one at any depth, straight from its zip bytes (not through [`NativeJar`], whose read caps
//! and skipped entries are part of what leaked). The pack is refused when any of these holds,
//! and the refusal names the first one found, with its jar and class or resource:
//!
//! - **(a) declared configs.** The loader metadata names Mixin configs: `fabric.mod.json` has a
//!   `mixins` field that is anything but an empty array (or `fabric.mod.json` cannot be parsed,
//!   so whether it does is unknown); a NeoForge/Forge `mods.toml` has a `[[mixins]]` table; the
//!   manifest has a `MixinConfigs` attribute.
//! - **(b) a reference to Mixin.** A class file's constant pool names anything under
//!   `org/spongepowered/asm/mixin/` (or its dotted form, for `Class.forName`). Every `@Mixin`
//!   class does (its annotation descriptor), and so does every caller of
//!   `Mixins.addConfiguration`, every `IMixinConfigPlugin`, and MixinExtras and MixinSquared.
//!   Every `.class` entry is searched, `module-info`, `package-info` and `META-INF/versions/`
//!   included. The search is over the raw class bytes: every string a class file holds lives
//!   in its constant pool, so this is the constant-pool check without a class parser.
//! - **(c) a config resource.** A `.json` resource reads as a Mixin config: a top-level
//!   `"package"` with any of `"mixins"`, `"client"` or `"server"`. Whether anything names the
//!   config does not matter. JSON that strict parsing rejects (Mixin reads configs with a
//!   lenient Gson: comments, unquoted names) counts when it holds the word `package` and one of
//!   the other three.
//! - **(d) a jar it cannot read in full.** A jar (top-level or nested) that is not a readable
//!   zip, an entry that fails to inflate or check, a nested jar past the size [`NativeJar`]
//!   keeps (`MAX_RESOURCE_BYTES`), a jar holding nested jars whose resources together pass the
//!   budget [`NativeJar`] keeps (`MAX_RESOURCE_TOTAL`, so a nested jar may be dropped), nesting
//!   deeper than the nested-jar walk goes, more nested jars than it takes, or more bytes than
//!   this check reads. Nothing is ever skipped silently: what the check cannot read might hold
//!   a mixin.
//!
//! The rule is deliberately blunt and stricter than the game: it refuses a nested jar no
//! loader would select, a config nothing names, a library that only mentions Mixin. Over-
//! refusing is safe; it costs only packs the interpreter could have run. It does not look at
//! the side (client or server) or at `required`: any Mixin at all refuses.
//!
//! **Where.** Every launcher that runs a pack's Java on the interpreter calls it before any of
//! that Java runs: the mod's server and client starts (`mod/src/content.rs`,
//! `mod/src/client.rs`), the `horizon-native-java` CLI (its census and `--parity-facts` runs,
//! for the jar and its `--link`ed jars) and the `pack-memory-slope` benchmark. HotSpot
//! (`decaf-hotspot`) runs the real Mixin and never calls it.

use super::*;
use std::io::Read as _;

/// The prefix of Mixin's API in a class file (internal names and descriptors).
const MIXIN_INTERNAL: &[u8] = b"org/spongepowered/asm/mixin/";
/// The same, as a binary name in a string constant (`Class.forName`).
const MIXIN_DOTTED: &[u8] = b"org.spongepowered.asm.mixin.";
/// The largest single entry (a class, a JSON resource, a manifest) this check inflates.
const MAX_SCANNED_ENTRY: u64 = 64 * 1024 * 1024;
/// The most inflated bytes one pack check reads, nested jars included (a zip bomb stops here).
const MAX_SCANNED_TOTAL: u64 = 1024 * 1024 * 1024;

/// Which rule refused the pack (see the module docs).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MixinTrigger {
    /// (a) Loader metadata declares Mixin configs.
    DeclaredConfigs,
    /// (b) A class references Mixin's API.
    MixinReference,
    /// (c) A resource reads as a Mixin config.
    ConfigResource,
    /// (d) A jar the check cannot read in full.
    Unreadable,
}

/// Why the interpreter refuses a pack: the first [`MixinTrigger`] found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MixinRefusal {
    pub trigger: MixinTrigger,
    /// The jar it is in: a top-level jar's name, then `!entry` for each nesting level
    /// (`outer.jar!META-INF/jars/inner.jar`).
    pub jar: String,
    /// What was found there, naming the class or resource.
    pub detail: String,
}

impl std::fmt::Display for MixinRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "the interpreter cannot apply Mixin, so it runs no pack with any: {}: {}",
            self.jar, self.detail
        )
    }
}

/// The interpreter's refusal of the pack `jars` (each top-level jar's name and zip bytes), or
/// `None` when nothing in it has Mixin. See the module docs.
pub fn pack_mixin_refusal<'a>(
    jars: impl IntoIterator<Item = (&'a str, &'a [u8])>,
) -> Option<MixinRefusal> {
    let mut scan = Scan { scanned: 0 };
    for (name, bytes) in jars {
        let mut nested = 0;
        if let Err(refusal) = scan.jar(name, bytes, 0, &mut nested) {
            return Some(refusal);
        }
    }
    None
}

/// One pack check: what it has inflated so far.
struct Scan {
    scanned: u64,
}

impl Scan {
    /// Check the jar `bytes`, `name` its path for a refusal, `depth` how deep it is nested (0 for
    /// a top-level jar) and `nested` how many nested jars its top-level jar holds so far.
    fn jar(
        &mut self,
        name: &str,
        bytes: &[u8],
        depth: usize,
        nested: &mut usize,
    ) -> Result<(), MixinRefusal> {
        let refuse = |trigger, detail: String| MixinRefusal {
            trigger,
            jar: name.to_owned(),
            detail,
        };
        let unreadable = |detail: String| refuse(MixinTrigger::Unreadable, detail);
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes))
            .map_err(|error| unreadable(format!("cannot be read as a jar: {error}")))?;

        // (d) NativeJar keeps a jar's resources (every entry but its classes) only up to a shared
        // budget, so past it a nested jar may be dropped without a word. Rather than mirror its
        // entry-order accounting, a jar that holds a nested jar must fit the budget whole.
        let mut holds_jar = false;
        let mut resources: u64 = 0;
        for index in 0..zip.len() {
            let entry = zip
                .by_index_raw(index)
                .map_err(|error| unreadable(format!("entry {index} cannot be read: {error}")))?;
            let entry_name = entry_name(&entry, index).map_err(unreadable)?;
            if entry.is_dir() || entry_name.ends_with(".class") {
                continue;
            }
            holds_jar |= is_jar(&entry_name);
            resources = resources.saturating_add(entry.size());
        }
        if holds_jar && resources > MAX_RESOURCE_TOTAL as u64 {
            return Err(unreadable(format!(
                "holds nested jars and {resources} bytes of resources, past the {MAX_RESOURCE_TOTAL}-byte budget the interpreter reads, so a nested jar may be left out"
            )));
        }

        for index in 0..zip.len() {
            let mut entry = zip
                .by_index(index)
                .map_err(|error| unreadable(format!("entry {index} cannot be read: {error}")))?;
            let entry_name = entry_name(&entry, index).map_err(unreadable)?;
            if entry.is_dir() {
                continue;
            }
            let lower = entry_name.to_ascii_lowercase();
            let kind = if lower.ends_with(".class") {
                Kind::Class
            } else if is_jar(&entry_name) {
                Kind::Jar
            } else if lower.ends_with(".json") {
                Kind::Json
            } else if matches!(
                entry_name.as_str(),
                "META-INF/neoforge.mods.toml" | "META-INF/mods.toml"
            ) {
                Kind::ModsToml
            } else if entry_name.eq_ignore_ascii_case("META-INF/MANIFEST.MF") {
                Kind::Manifest
            } else {
                // Assets, data, lang files: nothing the rule reads.
                continue;
            };
            let limit = if kind == Kind::Jar {
                MAX_RESOURCE_BYTES as u64
            } else {
                MAX_SCANNED_ENTRY
            };
            let content = self
                .read(&mut entry, limit)
                .map_err(|why| unreadable(format!("{entry_name} {why}")))?;
            drop(entry);
            match kind {
                Kind::Class => {
                    if contains(&content, MIXIN_INTERNAL) || contains(&content, MIXIN_DOTTED) {
                        let class = entry_name.strip_suffix(".class").unwrap_or(&entry_name);
                        return Err(refuse(
                            MixinTrigger::MixinReference,
                            format!(
                                "class {class} references Mixin (org/spongepowered/asm/mixin/)"
                            ),
                        ));
                    }
                }
                Kind::Json => {
                    if entry_name == "fabric.mod.json" {
                        if let Some(why) = fabric_declares_mixins(&content) {
                            return Err(refuse(MixinTrigger::DeclaredConfigs, why));
                        }
                    } else if looks_like_mixin_config(&content) {
                        return Err(refuse(
                            MixinTrigger::ConfigResource,
                            format!(
                                "resource {entry_name} is a Mixin config (\"package\" with \"mixins\", \"client\" or \"server\")"
                            ),
                        ));
                    }
                }
                Kind::ModsToml => {
                    if toml_declares_mixins(&content) {
                        return Err(refuse(
                            MixinTrigger::DeclaredConfigs,
                            format!("{entry_name} declares Mixin configs ([[mixins]])"),
                        ));
                    }
                }
                Kind::Manifest => {
                    if manifest_declares_mixins(&content) {
                        return Err(refuse(
                            MixinTrigger::DeclaredConfigs,
                            format!("{entry_name} declares Mixin configs (MixinConfigs)"),
                        ));
                    }
                }
                Kind::Jar => {
                    // The nested-jar walk (`nested_jars.rs`) reads nested jars `MAX_NESTING`
                    // levels deep and at most `MAX_NESTED_JARS` of them per top-level jar.
                    *nested += 1;
                    if depth + 1 > nested_jars::MAX_NESTING {
                        return Err(unreadable(format!(
                            "nested jar {entry_name} is nested more than {} jars deep, past what the interpreter reads",
                            nested_jars::MAX_NESTING
                        )));
                    }
                    if *nested > nested_jars::MAX_NESTED_JARS {
                        return Err(unreadable(format!(
                            "nested jar {entry_name} is past the {} nested jars the interpreter reads",
                            nested_jars::MAX_NESTED_JARS
                        )));
                    }
                    self.jar(&format!("{name}!{entry_name}"), &content, depth + 1, nested)?;
                }
            }
        }
        Ok(())
    }

    /// The whole inflated content of `entry`, at most `limit` bytes, counted against the pack's
    /// budget; or why it cannot be read in full (the zip reader checks the CRC at its end).
    fn read(
        &mut self,
        entry: &mut zip::read::ZipFile<'_, impl std::io::Read>,
        limit: u64,
    ) -> Result<Vec<u8>, String> {
        let declared = entry.size();
        if declared > limit {
            return Err(format!(
                "is {declared} bytes, past the {limit}-byte limit of what the interpreter reads"
            ));
        }
        let mut content = Vec::with_capacity(declared as usize);
        entry
            .take(limit + 1)
            .read_to_end(&mut content)
            .map_err(|error| format!("cannot be read: {error}"))?;
        let read = content.len() as u64;
        if read > limit {
            return Err(format!(
                "inflates past the {limit}-byte limit of what the interpreter reads"
            ));
        }
        self.scanned = self.scanned.saturating_add(read);
        if self.scanned > MAX_SCANNED_TOTAL {
            return Err(format!(
                "is past the {MAX_SCANNED_TOTAL} bytes one pack check reads"
            ));
        }
        Ok(content)
    }
}

/// What an entry is to the rule.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Class,
    Jar,
    Json,
    ModsToml,
    Manifest,
}

/// An entry's name, or why it has none the check can use.
fn entry_name(
    entry: &zip::read::ZipFile<'_, impl std::io::Read>,
    index: usize,
) -> Result<String, String> {
    entry
        .name()
        .map(std::borrow::Cow::into_owned)
        .map_err(|error| format!("entry {index} has no readable name: {error}"))
}

/// Whether an entry is a nested jar by its name (any case: a loader names it by path).
fn is_jar(name: &str) -> bool {
    name.to_ascii_lowercase().ends_with(".jar")
}

/// Whether `needle` occurs in `haystack`.
fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

/// (a) Why `fabric.mod.json` counts as declaring Mixin configs: a `mixins` field that is not an
/// empty array, or a document this check cannot parse (so whether it has one is unknown).
fn fabric_declares_mixins(content: &[u8]) -> Option<String> {
    let Ok(serde_json::Value::Object(metadata)) = serde_json::from_slice(content) else {
        return Some(
            "fabric.mod.json cannot be parsed as a JSON object, so whether it declares Mixin configs is unknown".to_owned(),
        );
    };
    match metadata.get("mixins") {
        None => None,
        Some(serde_json::Value::Array(configs)) if configs.is_empty() => None,
        Some(configs) => Some(format!(
            "fabric.mod.json declares Mixin configs (\"mixins\": {configs})"
        )),
    }
}

/// (c) Whether a JSON resource reads as a Mixin config: a top-level `"package"` with any of
/// `"mixins"`, `"client"`, `"server"`. JSON strict parsing rejects is held to its words, since
/// Mixin's lenient Gson takes comments, unquoted names and single quotes.
fn looks_like_mixin_config(content: &[u8]) -> bool {
    const LISTS: [&str; 3] = ["mixins", "client", "server"];
    // Almost every JSON in a mod (models, recipes, lang) has no `package` at all.
    if !contains(content, b"package") {
        return false;
    }
    match serde_json::from_slice::<serde_json::Value>(content) {
        Ok(serde_json::Value::Object(config)) => {
            config.contains_key("package") && LISTS.iter().any(|list| config.contains_key(*list))
        }
        Ok(_) => false,
        Err(_) => {
            let text = String::from_utf8_lossy(content);
            has_word(&text, "package") && LISTS.iter().any(|list| has_word(&text, list))
        }
    }
}

/// Whether `word` occurs in `text` with no identifier character on either side.
fn has_word(text: &str, word: &str) -> bool {
    let ident = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    text.match_indices(word).any(|(at, _)| {
        let before = text[..at].chars().next_back();
        let after = text[at + word.len()..].chars().next();
        !before.is_some_and(ident) && !after.is_some_and(ident)
    })
}

/// (a) Whether a NeoForge/Forge `mods.toml` declares Mixin configs: a `[[mixins]]` table, or a
/// `mixins = [...]` array of inline tables.
fn toml_declares_mixins(content: &[u8]) -> bool {
    String::from_utf8_lossy(content).lines().any(|line| {
        let line: String = line
            .split('#')
            .next()
            .unwrap_or("")
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect();
        line.starts_with("[[mixins]]") || line.starts_with("mixins=")
    })
}

/// (a) Whether a manifest declares Mixin configs (`MixinConfigs:`, any case: manifest attribute
/// names are case-insensitive).
fn manifest_declares_mixins(content: &[u8]) -> bool {
    String::from_utf8_lossy(content).lines().any(|line| {
        line.split_once(':')
            .is_some_and(|(name, _)| name.trim().eq_ignore_ascii_case("MixinConfigs"))
    })
}

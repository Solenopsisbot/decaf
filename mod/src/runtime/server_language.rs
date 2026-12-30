//! What a mod's own language file puts into 26.3's `Language` on a dedicated server.
//!
//! `Language.<clinit>` stores `loadDefault()`. On a server Fabric's `server.LanguageMixin`
//! redirects that method's last `Map.copyOf` (javap): after the vanilla file and its deprecations
//! it puts every pair of every non-builtin mod's `assets/<namespace>/lang/en_us.json` into the map
//! (`ServerLanguageUtil.getModLanguageFiles`, `ModNioPackResources.readNamespaces`). So a key a
//! mod's file has is in the language with that file's value, whatever the vanilla table says.
//!
//! **The table** ([`ModLanguage`]) answers such keys only. The order the files are put in is not
//! decided here: every file with the key has to give the same text. A key no file has is the
//! vanilla table's, which a server launch is not given: it stays counted. So does a key a file
//! that cannot be read exactly may have. Gson reads those files leniently; a file that is not
//! a strict JSON object of texts is only known not to have a key when its bytes hold neither
//! the key nor a `\u` escape that could spell it.
//!
//! **What is asked** ([`StdHost::mod_language_exact`]): the Fabric classes above are known by
//! SHA-256, that Mixin applies, and no other one changes `Language` or what fills it; nothing in the
//! pack can store another `Language` by name ([`crate::runtime::default_language`]).
//!
//! **The text** ([`StdHost::mod_translation`]) is `Component.getString()` of a translation with no
//! arguments, siblings or fallback, whose template has no `%`. `TranslatableContents` keeps the
//! caller's argument array and reads it at the first `getString()`. The runtime has a copy of that
//! array from when the component was made, so a translation with arguments stays counted here. A
//! caller that holds the live array fills [`StdHost::mod_translation_template`] from it.
use crate::runtime::hotspot_api::blocks::sha256::sha256;
use crate::runtime::{MethodRef, NativeJar, ResourceBytes, StdHost, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::{Arc, OnceLock};

pub(crate) const FABRIC_MIXIN: &str = crate::runtime::fabric_api_0_168_0_26_3::SERVER_LANGUAGE_MIXIN;
pub(crate) const FILES: &str = crate::runtime::fabric_api_0_168_0_26_3::SERVER_LANGUAGE_UTIL;
pub(crate) const NAMESPACES: &str = crate::runtime::fabric_api_0_168_0_26_3::MOD_NIO_PACK_RESOURCES;

pub(crate) const CONTENTS: &str = "net/minecraft/network/chat/contents/TranslatableContents";

/// What `Language.loadFromJson` reads a file with, from the game's own Gson 2.14.0 (javap): a key
/// that is there twice is no error.
pub(crate) const GSON: [&str; 5] = [
    "com/google/gson/Gson",
    "com/google/gson/JsonObject",
    "com/google/gson/internal/LinkedTreeMap",
    "com/google/gson/internal/bind/JsonElementTypeAdapter",
    "com/google/gson/stream/JsonReader",
];

/// Declared Fabric API 0.168.0+26.3 server-language classes (`fabric_api_0_168_0_26_3.rs`).
const FABRIC_API_CLASSES: [(&str, &str); 3] =
    crate::runtime::fabric_api_0_168_0_26_3::SERVER_LANGUAGE_CLASSES;

/// One `lang/en_us.json` of a mod.
struct File {
    bytes: ResourceBytes,
    /// Fabric puts it into the language. Otherwise the jar has it under a name whose reading is
    /// not decided here, and it only takes answers away.
    read: bool,
}

/// Where the keys are, built at the first question.
#[derive(Default)]
struct Index {
    /// The hash of a key and a file that has it, sorted.
    keys: Vec<(u64, u32)>,
    /// The files that are not strict JSON objects of texts.
    unread: Vec<u32>,
}

/// The language files of the mods a dedicated server's launch selected.
#[derive(Clone)]
pub struct ModLanguage {
    files: Arc<[File]>,
    /// Mixin interfaces proven from bytecode to add only non-colliding `@Invoker` methods onto
    /// [`NAMESPACES`].
    pure_namespace_invokers: Arc<BTreeSet<String>>,
    index: Arc<OnceLock<Index>>,
}

impl std::fmt::Debug for ModLanguage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ModLanguage({} files)", self.files.len())
    }
}

fn hash(key: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    key.hash(&mut hasher);
    hasher.finish()
}

/// The pairs of the file `bytes`, when it is a strict JSON object of texts. A key that is there
/// with different texts has none: `JsonObject.add` keeps the last, which is not relied on.
fn pairs(bytes: &[u8]) -> Option<BTreeMap<String, Option<String>>> {
    // What follows only splits a document that is known to be valid.
    serde_json::from_slice::<serde_json::Map<String, serde_json::Value>>(bytes).ok()?;
    let (mut texts, mut outside) = (Vec::new(), Vec::new());
    let mut at = 0;
    while let Some(byte) = bytes.get(at) {
        let start = at;
        at += 1;
        if *byte == b'"' {
            while *bytes.get(at)? != b'"' {
                at += if bytes[at] == b'\\' { 2 } else { 1 };
            }
            at += 1;
            texts.push(&bytes[start..at]);
        } else if !byte.is_ascii_whitespace() {
            outside.push(*byte);
        }
    }
    // One object, and each value a text: also one that a later pair replaces.
    let flat = format!("{{{}}}", vec![":"; texts.len() / 2].join(","));
    if outside != flat.as_bytes() {
        return None;
    }
    let mut pairs: BTreeMap<String, Option<String>> = BTreeMap::new();
    for pair in texts.as_chunks::<2>().0 {
        let key: String = serde_json::from_slice(pair[0]).ok()?;
        let text: String = serde_json::from_slice(pair[1]).ok()?;
        pairs
            .entry(key)
            .and_modify(|held| {
                if held.as_ref() != Some(&text) {
                    *held = None;
                }
            })
            .or_insert(Some(text));
    }
    Some(pairs)
}

/// A key that is spelled in JSON as it is, but for `\u` escapes, and that names no pool.
fn plain_key(key: &str) -> bool {
    !key.is_empty()
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

fn holds(bytes: &[u8], text: &[u8]) -> bool {
    bytes.windows(text.len()).any(|window| window == text)
}

/// Whether Fabric reads the jar's entry `name` as a language file (`Some(true)`), another reader
/// may (`Some(false)`), or it is none.
fn language_file(name: &str) -> Option<bool> {
    if !name.ends_with("en_us.json") {
        return None;
    }
    if name.contains('\\') {
        return Some(false);
    }
    let parts: Vec<&str> = name.split('/').collect();
    if let ["assets", namespace, "lang", "en_us.json"] = parts[..]
        && !matches!(namespace, "" | "." | "..")
    {
        // `ModNioPackResources.RESOURCE_PACK_PATH`: another directory is ignored with a warning.
        return namespace
            .bytes()
            .all(|b| {
                b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_' | b'.')
            })
            .then_some(true);
    }
    // A name the zip file system would have to normalize first.
    parts
        .iter()
        .any(|part| matches!(*part, "" | "." | ".."))
        .then_some(false)
}

/// Inherited methods of `ModNioPackResources` (`Object`, `AutoCloseable`, `PackMetadataResources`,
/// `PackResources`, `ModPackResources`; verified via `javap` of 26.3 and Fabric API 0.168.0+26.3).
const INHERITED_NAMESPACE_METHODS: &[(&str, &str)] = &[
    // java/lang/Object
    ("getClass", "()Ljava/lang/Class;"),
    ("hashCode", "()I"),
    ("equals", "(Ljava/lang/Object;)Z"),
    ("clone", "()Ljava/lang/Object;"),
    ("toString", "()Ljava/lang/String;"),
    ("notify", "()V"),
    ("notifyAll", "()V"),
    ("wait", "()V"),
    ("wait", "(J)V"),
    ("wait", "(JI)V"),
    ("finalize", "()V"),
    // java/lang/AutoCloseable & PackMetadataResources
    ("close", "()V"),
    (
        "location",
        "()Lnet/minecraft/server/packs/PackLocationInfo;",
    ),
    (
        "getRootResource",
        "([Ljava/lang/String;)Lnet/minecraft/server/packs/resources/IoSupplier;",
    ),
    (
        "getMetadataSection",
        "(Lnet/minecraft/server/packs/metadata/MetadataSectionType;)Ljava/lang/Object;",
    ),
    // PackResources
    (
        "getResource",
        "(Lnet/minecraft/server/packs/PackType;Lnet/minecraft/resources/Identifier;)Lnet/minecraft/server/packs/resources/IoSupplier;",
    ),
    (
        "listResources",
        "(Lnet/minecraft/server/packs/PackType;Ljava/lang/String;Ljava/lang/String;Lnet/minecraft/server/packs/PackResources$ResourceOutput;)V",
    ),
    (
        "getNamespaces",
        "(Lnet/minecraft/server/packs/PackType;)Ljava/util/Set;",
    ),
    ("packId", "()Ljava/lang/String;"),
    ("knownPackInfo", "()Ljava/util/Optional;"),
    // ModPackResources
    (
        "getFabricModMetadata",
        "()Lnet/fabricmc/loader/api/metadata/ModMetadata;",
    ),
    (
        "createOverlay",
        "(Ljava/lang/String;)Lnet/fabricmc/fabric/api/resource/v1/pack/ModPackResources;",
    ),
];

/// Whether `file` is a Mixin interface targeting `target` that adds only non-colliding `@Invoker`
/// methods (abstract instance or public static; no default instance methods, no fields, no
/// superinterfaces, no `@Implements`, no `<clinit>`/`<init>`, no `@Mutable`, no injectors/overwrites,
/// no unresolved selectors). Anything unrecognised returns `false`.
fn pure_invoker_mixin(
    file: &crate::runtime::ClassFile,
    target: &str,
    target_methods: &BTreeSet<(String, String)>,
) -> bool {
    const ACC_PUBLIC: u16 = 0x0001;
    const ACC_STATIC: u16 = 0x0008;
    const ACC_INTERFACE: u16 = 0x0200;
    const ACC_ABSTRACT: u16 = 0x0400;
    const ACC_SYNTHETIC: u16 = 0x1000;
    if file.access_flags().is_none_or(|f| f & ACC_INTERFACE == 0)
        || !file.interfaces().is_empty()
        || !file.meta.soft_implements.is_empty()
        || !file.fields.is_empty()
        || file.methods.is_empty()
    {
        return false;
    }
    let methods_shape_ok = file.methods.iter().all(|m| {
        if matches!(m.name.as_str(), "<clinit>" | "<init>") {
            return false;
        }
        let abstract_instance =
            m.access & ACC_ABSTRACT != 0 && m.access & ACC_STATIC == 0 && m.code.is_none();
        let public_static = m.access & ACC_STATIC != 0
            && m.access & ACC_PUBLIC != 0
            && m.access & ACC_ABSTRACT == 0
            && m.access & ACC_SYNTHETIC == 0;
        abstract_instance || public_static
    });
    if !methods_shape_ok {
        return false;
    }
    let summary =
        crate::runtime::mixin_handlers::summarize(&file.name, &|name| (name == file.name).then_some(file));
    summary.opaque.is_none()
        && summary.targets == [target]
        && summary.interfaces.is_empty()
        && summary.added_fields.is_empty()
        && summary.mutable.is_empty()
        && !summary.members.is_empty()
        && summary.members.iter().all(|member| {
            member.role == crate::runtime::mixin_handlers::Role::Invoker
                && !member.selectors.is_empty()
                && member
                    .selectors
                    .iter()
                    .all(|sel| matches!(sel, crate::runtime::mixin_handlers::Selector::Exact { .. }))
                && !target_methods.contains(&(member.name.clone(), member.descriptor.clone()))
        })
}

/// Whether `mixin` (internal name) is listed in at least one Mixin config of the pack and every
/// config that covers it has no `plugin`, no `refmap`, and no `parent`.
fn plain_mixin_config(mixin: &str, configs: &[crate::runtime::MixinConfig]) -> bool {
    let dotted = mixin.replace('/', ".");
    let mut matched = false;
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
            matched = true;
            if config.plugin.is_some() || config.refmap.is_some() || config.parent.is_some() {
                return false;
            }
        }
    }
    matched
}

impl ModLanguage {
    /// The language files of `jars`, all the mods the launch selected. `None` without Fabric's
    /// `server.LanguageMixin`, which is what reads them.
    pub fn of(jars: &[NativeJar]) -> Result<Option<Self>, String> {
        if !jars.iter().any(|jar| jar.contains_class(FABRIC_MIXIN)) {
            return Ok(None);
        }
        Self::known(jars, &FABRIC_API_CLASSES).map(Some)
    }

    fn known(jars: &[NativeJar], known: &[(&'static str, &str)]) -> Result<Self, String> {
        let mut files = Vec::new();
        let mut found = BTreeSet::new();
        let mut other = BTreeSet::new();
        let mut namespace_methods: BTreeSet<(String, String)> = INHERITED_NAMESPACE_METHODS
            .iter()
            .map(|&(name, desc)| (name.to_owned(), desc.to_owned()))
            .collect();
        let mut all_configs = Vec::new();
        let mut has_root_refmap_or_config_error = false;
        for jar in jars {
            if jar.resources.contains_key("mixin.refmap.json")
                || !jar.mixin_config_errors().is_empty()
            {
                has_root_refmap_or_config_error = true;
            }
            all_configs.extend(jar.mixin_configs());
            let id = jar.fabric_id.as_deref().unwrap_or("a jar without an id");
            if let Some(class) = GSON
                .iter()
                .chain(&[
                    crate::runtime::default_language::LANGUAGE,
                    "net/minecraft/server/packs/PackType",
                    "net/minecraft/network/chat/Component",
                    "net/minecraft/network/chat/MutableComponent",
                    "net/minecraft/network/chat/FormattedText",
                    "net/minecraft/network/chat/ComponentContents",
                    CONTENTS,
                ])
                .chain(&crate::runtime::default_language::READERS)
                .find(|class| jar.contains_class(class) || jar.classes.versioned.contains(**class))
            {
                return Err(format!("{id} has its own {class}"));
            }
            for &(class, digest) in known {
                if jar.classes.versioned.contains(class) {
                    other.insert(class);
                }
                let Some(file) = jar.classes.get(class) else {
                    continue;
                };
                let actual: String = sha256(&file.raw)
                    .iter()
                    .map(|byte| format!("{byte:02x}"))
                    .collect();
                if actual == digest {
                    found.insert(class);
                    if class == NAMESPACES {
                        namespace_methods.extend(
                            file.methods
                                .iter()
                                .map(|m| (m.name.to_string(), m.descriptor.to_string())),
                        );
                    }
                } else {
                    other.insert(class);
                }
            }
            for name in jar.resources.keys() {
                let Some(read) = language_file(name) else {
                    continue;
                };
                let bytes = jar
                    .resource_bytes
                    .get(name)
                    .ok_or_else(|| format!("{id}'s {name} was not kept"))?
                    .clone();
                files.push(File { bytes, read });
            }
        }
        // Knot loads one of the copies: each has to be the declared Fabric API file.
        let reviewed: BTreeSet<&'static str> = found.difference(&other).copied().collect();
        if let Some(class) = [FABRIC_MIXIN, FILES, NAMESPACES]
            .into_iter()
            .find(|class| !reviewed.contains(class))
        {
            return Err(format!("{class} is not the declared Fabric API file"));
        }
        let mut valid_invokers = BTreeSet::new();
        let mut bad_invokers = BTreeSet::new();
        if !has_root_refmap_or_config_error {
            for jar in jars {
                for name in &jar.classes.versioned {
                    bad_invokers.insert(name.clone());
                }
                for (name, file) in jar
                    .classes
                    .annotated_iter("Lorg/spongepowered/asm/mixin/Mixin;")
                {
                    if pure_invoker_mixin(file, NAMESPACES, &namespace_methods)
                        && plain_mixin_config(name, &all_configs)
                    {
                        valid_invokers.insert(name.to_string());
                    } else {
                        bad_invokers.insert(name.to_string());
                    }
                }
            }
        }
        let pure_namespace_invokers: BTreeSet<String> =
            valid_invokers.difference(&bad_invokers).cloned().collect();
        Ok(Self {
            files: files.into(),
            pure_namespace_invokers: Arc::new(pure_namespace_invokers),
            index: Arc::default(),
        })
    }

    fn index(&self) -> &Index {
        self.index.get_or_init(|| {
            let mut index = Index::default();
            for (at, file) in self.files.iter().enumerate() {
                let at = at as u32;
                match pairs(&file.bytes.transient()) {
                    Some(pairs) => index.keys.extend(pairs.keys().map(|key| (hash(key), at))),
                    None => index.unread.push(at),
                }
            }
            index.keys.sort_unstable();
            index
        })
    }

    /// The text of `key` in the server's language, or `None` when a mod's file does not decide it.
    pub fn text(&self, key: &str) -> Option<String> {
        if !plain_key(key) {
            return None;
        }
        let index = self.index();
        for at in &index.unread {
            let bytes = self.files[*at as usize].bytes.transient();
            if holds(&bytes, key.as_bytes()) || holds(&bytes, b"\\u") {
                return None;
            }
        }
        let wanted = hash(key);
        let first = index.keys.partition_point(|(hash, _)| *hash < wanted);
        let mut text: Option<String> = None;
        for (_, at) in index.keys[first..]
            .iter()
            .take_while(|(hash, _)| *hash == wanted)
        {
            let file = &self.files[*at as usize];
            let pairs = pairs(&file.bytes.transient())?;
            // Another key with the same hash.
            let Some(value) = pairs.get(key) else {
                continue;
            };
            let value = value.as_ref()?;
            if !file.read || text.as_ref().is_some_and(|text| text != value) {
                return None;
            }
            text = Some(value.clone());
        }
        text
    }

    /// Whether `class` was proven from its bytecode to be a pure `@Invoker` Mixin interface on
    /// [`NAMESPACES`] with no colliding method names, fields, or `<clinit>`.
    pub(crate) fn is_pure_namespace_invoker(&self, class: &str) -> bool {
        self.pure_namespace_invokers.contains(class)
    }
}

impl StdHost {
    /// The language files of the mods this server launch selected. Without them,
    /// `Language.getInstance()` and every translation's text stay counted.
    pub fn set_server_mod_language(&mut self, language: ModLanguage) {
        if self.is_dedicated_server() {
            self.client.mod_language = Some(language);
        }
    }

    /// The launch is not the pinned server game after all.
    pub fn withdraw_server_mod_language(&mut self) {
        self.client.mod_language = None;
    }

    /// `Language.getInstance()` on a dedicated server whose language is the one its files made.
    pub(crate) fn mod_language_instance(&self, r: &MethodRef) -> Option<Value> {
        (r.owner == crate::runtime::default_language::LANGUAGE
            && r.name == "getInstance"
            && r.descriptor == "()Lnet/minecraft/locale/Language;"
            && self.mod_language_exact())
        .then(|| {
            crate::runtime::game_object::client_value(crate::runtime::default_language::DEFAULT_LANGUAGE.to_owned())
        })
    }

    /// `has(key)` on that language, for a key of a mod's file. The object is immutable: it keeps
    /// its answers whatever `Language` is current now.
    pub(crate) fn mod_language_has(
        &self,
        r: &MethodRef,
        receiver: &Value,
        args: &[Value],
    ) -> Option<Value> {
        let Value::Host(handle) = receiver else {
            return None;
        };
        if handle.key() != crate::runtime::default_language::DEFAULT_LANGUAGE
            || r.name != "has"
            || r.descriptor != "(Ljava/lang/String;)Z"
        {
            return None;
        }
        let [Value::Ref(Some(key))] = args else {
            return None;
        };
        self.client.mod_language.as_ref()?.text(key)?;
        Some(Value::Int(1))
    }

    /// `getString()` of the component `value`, a translation whose text a mod's file decides.
    pub(crate) fn mod_translation_text(&self, value: &Value) -> Option<String> {
        self.client.mod_language.as_ref()?;
        let state = crate::runtime::host_component::state_of(value, Some(&self.component_states))?;
        if state.args.is_some() || state.base.contains_key("with") {
            return None;
        }
        self.mod_translation_template(value)
            .filter(|text| !text.contains('%') && crate::runtime::facade_text::is_plain_string_arg(text))
    }

    /// The template of the translation `value` in this server's language, when a mod's file decides
    /// it and `getString()` prints nothing beside it: no sibling, and no fallback that could
    /// replace it. It says nothing of the arguments, which are the caller's live array.
    pub fn mod_translation_template(&self, value: &Value) -> Option<String> {
        let language = self.client.mod_language.as_ref()?;
        let state = crate::runtime::host_component::state_of(value, Some(&self.component_states))?;
        let style = crate::runtime::host_component::CODEC_STYLE_KEYS;
        if !state.siblings.is_empty()
            || !state.base.keys().all(|key| {
                matches!(key.as_str(), "translate" | "with") || style.contains(&key.as_str())
            })
        {
            return None;
        }
        let template = language.text(state.base.get("translate")?.as_str()?)?;
        (self.mod_language_exact() && self.translation_contents_kept()).then_some(template)
    }

    /// What `TranslatableContents.decompose` prints for `template` with `String` arguments. `None`
    /// for a `%` that is no `%s` or `%<n>$s` (`Language` rewrites some, `%%` is a literal, others
    /// are a format error) and for an index past the arguments (a format error too).
    pub fn filled_translation(template: &str, args: &[String]) -> Option<String> {
        // Repeated indexed arguments can expand a small template many times over.
        const MAX_TEXT: usize = 64 * 1024;
        if template.len() > MAX_TEXT {
            return None;
        }
        let mut parts = template.split('%');
        let mut text = parts.next()?.to_owned();
        let mut next = 0;
        for part in parts {
            let digits = part.bytes().take_while(u8::is_ascii_digit).count();
            let (at, rest) = if digits == 0 {
                next += 1;
                (next - 1, part.strip_prefix('s')?)
            } else {
                let at = part[..digits].parse::<usize>().ok()?.checked_sub(1)?;
                (at, part[digits..].strip_prefix("$s")?)
            };
            let arg = args.get(at)?;
            if text.len().checked_add(arg.len())?.checked_add(rest.len())? > MAX_TEXT {
                return None;
            }
            text.push_str(arg);
            text.push_str(rest);
        }
        crate::runtime::facade_text::is_plain_string_arg(&text).then_some(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::default_language::{LANGUAGE, READERS};
    use crate::runtime::mixin_handlers::testing::javac;
    use crate::runtime::{ClassFile, GameMixins, Host, LaunchMixinDecisions, Selection};
    use serde_json::json;
    use std::io::Write as _;

    const COMPONENT: &str = "net/minecraft/network/chat/Component";
    const KEY: &str = "demo.config.permissions";

    fn jar(entries: &[(&str, &[u8])]) -> NativeJar {
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let has_meta = entries.iter().any(|(name, _)| *name == "fabric.mod.json");
        let metadata: (&str, &[u8]) = (
            "fabric.mod.json",
            br#"{"schemaVersion": 1, "id": "demo", "version": "1"}"#,
        );
        let extra = (!has_meta).then_some(&metadata);
        for (name, bytes) in entries.iter().chain(extra) {
            zip.start_file(*name, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(bytes).unwrap();
        }
        NativeJar::from_bytes(&zip.finish().unwrap().into_inner()).unwrap()
    }

    fn language(entries: &[(&str, &[u8])]) -> ModLanguage {
        // One mod a file: a jar has one file of a name.
        let jars: Vec<NativeJar> = entries.iter().map(|entry| jar(&[*entry])).collect();
        let mut files = Vec::new();
        for jar in &jars {
            for name in jar.resources.keys() {
                if let Some(read) = language_file(name) {
                    let bytes = jar.resource_bytes[name].clone();
                    files.push(File { bytes, read });
                }
            }
        }
        ModLanguage {
            files: files.into(),
            pure_namespace_invokers: Arc::default(),
            index: Arc::default(),
        }
    }

    #[test]
    fn only_the_files_fabric_puts_in_are_read() {
        for (name, read) in [
            ("assets/demo/lang/en_us.json", Some(true)),
            ("assets/minecraft/lang/en_us.json", Some(true)),
            ("assets/a-b_c.1/lang/en_us.json", Some(true)),
            // `readNamespaces` ignores the directory.
            ("assets/Demo/lang/en_us.json", None),
            // The namespace `lang`, whose file would be `assets/lang/lang/en_us.json`.
            ("assets/lang/en_us.json", None),
            ("assets/demo/lang/sub/en_us.json", None),
            ("assets/demo/lang/de_de.json", None),
            ("data/demo/lang/en_us.json", None),
            ("/assets/demo/lang/en_us.json", Some(false)),
            ("assets//demo/lang/en_us.json", Some(false)),
            ("assets/x/../demo/lang/en_us.json", Some(false)),
            ("assets/../lang/en_us.json", Some(false)),
            ("assets\\demo\\lang\\en_us.json", Some(false)),
        ] {
            assert_eq!(language_file(name), read, "{name}");
        }
    }

    #[test]
    fn a_key_is_answered_only_when_every_file_decides_it() {
        let table = language(&[
            (
                "assets/one/lang/en_us.json",
                br#"{"demo.a": "A \"q\"", "demo.same": "S", "demo.differs": "1", "demo.x.y": "E"}"#,
            ),
            (
                "assets/two/lang/en_us.json",
                br#"{"demo.same": "S", "demo.differs": "2", "demo.value": "demo.only.a.value"}"#,
            ),
        ]);
        for (key, text) in [
            ("demo.a", Some("A \"q\"")),
            ("demo.same", Some("S")),
            ("demo.x.y", Some("E")),
            // The order of the mods would decide.
            ("demo.differs", None),
            // The vanilla table would.
            ("demo.absent", None),
            ("demo.only.a.value", None),
            ("", None),
        ] {
            assert_eq!(table.text(key).as_deref(), text, "{key}");
        }
        // Keys that could be spelled in another way, or that name a pool.
        let odd = language(&[(
            "assets/one/lang/en_us.json",
            br#"{"demo[~]": "P", "demo/a": "S"}"#,
        )]);
        assert_eq!(odd.text("demo[~]"), None);
        assert_eq!(odd.text("demo/a"), None);
    }

    /// Gson reads files this does not: they only take away the keys they may have.
    #[test]
    fn a_file_that_is_not_read_exactly_takes_its_keys_away() {
        let good: (&str, &[u8]) = (
            "assets/one/lang/en_us.json",
            br#"{"demo.a": "A", "demo.b": "B"}"#,
        );
        for other in [
            &b"{\"demo.b\": \"B\", // a comment\n}"[..],
            br#"{"demo.b": "B", "demo.b": "C"}"#,
            br#"{"demo.b": "C", "demo.b": "B", "demo.b": "B"}"#,
            br#"{"demo.b": 1, "demo.b": "B"}"#,
            br#"{"demo.b": {"x": "y"}, "demo.b": "B"}"#,
            br#"{"demo.b": 1}"#,
            br#"{"demo.b": "B""#,
        ] {
            let table = language(&[good, ("assets/two/lang/en_us.json", other)]);
            assert_eq!(table.text("demo.a").as_deref(), Some("A"));
            assert_eq!(table.text("demo.b"), None);
        }
        // JEI's own file has `_comment` twice.
        let commented = language(&[(
            "assets/one/lang/en_us.json",
            br#"{"_comment": "a \\", "_comment": "b", "demo.a": "A", "demo.b": "B", "demo.b": "B"}"#,
        )]);
        assert_eq!(commented.text("demo.a").as_deref(), Some("A"));
        assert_eq!(commented.text("demo.b").as_deref(), Some("B"));
        assert_eq!(commented.text("_comment"), None);
        // An escape may spell any key.
        let escaped = language(&[
            good,
            ("assets/two/lang/en_us.json", br#"{"demo.a": "Z", /**/}"#),
        ]);
        assert_eq!(escaped.text("demo.a"), None);
        // A file whose name is not decided.
        let odd = language(&[good, ("assets//two/lang/en_us.json", br#"{"demo.b": "B"}"#)]);
        assert_eq!(odd.text("demo.a").as_deref(), Some("A"));
        assert_eq!(odd.text("demo.b"), None);
    }

    fn mixin(target: &str, body: &str) -> String {
        format!(
            "import org.spongepowered.asm.mixin.*; import org.spongepowered.asm.mixin.gen.*;\n\
             import org.spongepowered.asm.mixin.injection.*;\n\
             @Mixin(targets = \"{}\") {body}",
            target.replace('/', ".")
        )
    }

    /// The reviewed classes' shapes under their own names, and Mixins of a pack beside them.
    fn compiled() -> Option<BTreeMap<String, Vec<u8>>> {
        let source = |class: &str, body: &str| {
            let (package, _) = class.rsplit_once('/').unwrap();
            (
                format!("{class}.java"),
                format!("package {}; {body}", package.replace('/', ".")),
            )
        };
        let redirect = |method: &str| {
            format!(
                "@Redirect(method = \"{method}\", at = @At(value = \"INVOKE\",\n\
                 target = \"Ljava/util/Map;copyOf(Ljava/util/Map;)Ljava/util/Map;\"))\n\
                 private static java.util.Map create(java.util.Map map) {{ return map; }}"
            )
        };
        let hook = |method: &str, at: &str| {
            format!(
                "@Inject(method = \"{method}\", at = @At(\"{at}\"))\n\
                 private void hook(\n\
                 org.spongepowered.asm.mixin.injection.callback.CallbackInfo ci) {{}}"
            )
        };
        let files = [
            source(GSON[1], "public class JsonObject {}"),
            source(LANGUAGE, "public class Language {}"),
            source(
                "org/spongepowered/asm/mixin/injection/Redirect",
                "public @interface Redirect { String[] method() default {}; At[] at(); }",
            ),
            source(
                FABRIC_MIXIN,
                &mixin(
                    LANGUAGE,
                    &format!("class LanguageMixin {{ {} }}", redirect("loadDefault")),
                ),
            ),
            source(FILES, "public final class ServerLanguageUtil {}"),
            source(
                NAMESPACES,
                "public class ModNioPackResources { public java.util.Set<String> readNamespaces() { return null; } }",
            ),
            source(
                "demo/PureNamespaceInvoker",
                &mixin(
                    NAMESPACES,
                    "public interface PureNamespaceInvoker { @Invoker(\"readNamespaces\") java.util.Set<String> demo$read(); }",
                ),
            ),
            source(
                "demo/CollidingNamespaceInvoker",
                &mixin(
                    NAMESPACES,
                    "public interface CollidingNamespaceInvoker { @Invoker(\"readNamespaces\") java.util.Set<String> readNamespaces(); }",
                ),
            ),
            source(
                "demo/Tail",
                &mixin(
                    LANGUAGE,
                    "class Tail { @Inject(method = \"loadDefault\", at = @At(\"TAIL\"))\n\
                     private static void hook(\n\
                     org.spongepowered.asm.mixin.injection.callback.CallbackInfo ci) {} }",
                ),
            ),
            source(
                "demo/Wraps",
                &mixin(
                    LANGUAGE,
                    &format!("class Wraps {{ {} }}", redirect("loadDefault")),
                ),
            ),
            source(
                "demo/Table",
                &mixin(
                    READERS[0],
                    &format!("class Table {{ {} }}", hook("has", "HEAD")),
                ),
            ),
            source(
                "demo/Prints",
                &mixin(
                    CONTENTS,
                    &format!("class Prints {{ {} }}", hook("decompose", "HEAD")),
                ),
            ),
            source(
                "demo/Text",
                &mixin(
                    COMPONENT,
                    &format!("class Text {{ {} }}", hook("getString", "HEAD")),
                ),
            ),
        ];
        let sources: Vec<(&str, &str)> = files
            .iter()
            .map(|(path, body)| (path.as_str(), body.as_str()))
            .collect();
        javac("server-language", &sources)
    }

    struct Launch {
        compiled: BTreeMap<String, Vec<u8>>,
        side: &'static str,
        real: bool,
        uninjected: bool,
        /// The Mixins that apply, with their targets.
        rows: Vec<(String, String)>,
        /// Reviewed classes whose bytes in the pack are other ones.
        edited: Vec<&'static str>,
        /// Decision rows beside those of `rows`.
        more: Vec<String>,
        opaque: Option<&'static str>,
    }

    impl Launch {
        fn new(compiled: &BTreeMap<String, Vec<u8>>) -> Self {
            Self {
                compiled: compiled.clone(),
                side: "SERVER",
                real: true,
                uninjected: true,
                rows: [
                    (FABRIC_MIXIN, LANGUAGE),
                    ("demo/PureNamespaceInvoker", NAMESPACES),
                    ("demo/Tail", LANGUAGE),
                ]
                .map(|(mixin, target)| (mixin.to_owned(), target.to_owned()))
                .into(),
                edited: Vec::new(),
                more: Vec::new(),
                opaque: None,
            }
        }

        fn with(mut self, mixin: &str, target: &str) -> Self {
            self.rows.push((mixin.to_owned(), target.to_owned()));
            self
        }

        fn table(&self) -> Result<ModLanguage, String> {
            let digests: Vec<(&'static str, String)> = FABRIC_API_CLASSES
                .iter()
                .map(|(class, _)| {
                    let bytes: &[u8] = if self.edited.contains(class) {
                        b"another file"
                    } else {
                        &self.compiled[*class]
                    };
                    let digest = sha256(bytes).iter().map(|b| format!("{b:02x}")).collect();
                    (*class, digest)
                })
                .collect();
            let known: Vec<(&'static str, &str)> = digests
                .iter()
                .map(|(class, digest)| (*class, digest.as_str()))
                .collect();
            let mut classes: Vec<(String, &[u8])> = FABRIC_API_CLASSES
                .iter()
                .map(|(class, _)| (format!("{class}.class"), &self.compiled[*class][..]))
                .collect();
            for invoker in [
                "demo/PureNamespaceInvoker",
                "demo/CollidingNamespaceInvoker",
            ] {
                classes.push((format!("{invoker}.class"), &self.compiled[invoker][..]));
            }
            let mut classes: Vec<(&str, &[u8])> = classes
                .iter()
                .map(|(name, bytes)| (name.as_str(), *bytes))
                .collect();
            classes.push((
                "fabric.mod.json",
                br#"{"schemaVersion":1,"id":"demo","version":"1","mixins":["demo.mixins.json"]}"#,
            ));
            classes.push((
                "demo.mixins.json",
                br#"{"required":true,"package":"demo","mixins":["PureNamespaceInvoker","CollidingNamespaceInvoker"]}"#,
            ));
            let mods = jar(&[(
                "assets/demo/lang/en_us.json",
                br#"{"demo.config.permissions": "Cheat Permissions", "demo.name": "Name: %s"}"#,
            )]);
            ModLanguage::known(&[jar(&classes), mods], &known)
        }

        fn host(&self) -> StdHost {
            let parsed: BTreeMap<&str, ClassFile> = self
                .compiled
                .iter()
                .map(|(name, bytes)| (name.as_str(), ClassFile::parse(bytes).unwrap()))
                .collect();
            let selected = self
                .rows
                .iter()
                .filter(|(_, target)| target.starts_with("net/minecraft/"))
                .map(|(mixin, target)| (mixin.clone(), [target.clone()].into()))
                .collect();
            let mut selection = Selection::build(&selected, vec![], &|class| parsed.get(class));
            selection.language_uninjected = self.uninjected;
            if let Some(opaque) = self.opaque {
                selection.replace_mixins(|_, m| {
                    (m.summary.mixin == opaque).then(|| Arc::new(m.opaque("a plugin edit".into())))
                });
            }
            let rows: Vec<String> = self
                .rows
                .iter()
                .map(|(mixin, target)| format!("{mixin}\t1\t{target}"))
                .chain(self.more.iter().cloned())
                .collect();
            let mut host = StdHost::new().with_environment_type(self.side);
            if self.real {
                host = host.with_real_fabric_selection();
            }
            host.set_launch_mixin_decisions(LaunchMixinDecisions::parse(&rows).unwrap());
            host.install_game_mixins(GameMixins::Selected(Arc::new(selection)));
            if let Ok(language) = self.table() {
                host.set_server_mod_language(language);
            }
            host
        }
    }

    fn call(owner: &str, name: &str, descriptor: &str) -> MethodRef {
        MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        }
    }

    /// `getString()` of `json` as the host answers it, and how many calls it counted.
    fn printed(host: &mut StdHost, component: &Value) -> (Value, usize) {
        let before = host.unknown_host_call_count();
        let get = call(COMPONENT, "getString", "()Ljava/lang/String;");
        let text = host.invoke_instance(&get, component, &[]).unwrap();
        (text, host.unknown_host_call_count() - before)
    }

    fn key(text: &str) -> Value {
        crate::runtime::host_component::translatable(text)
    }

    fn text(text: &str) -> Value {
        Value::Ref(Some(text.into()))
    }

    /// Whether the launch answers [`KEY`]'s text; it counts the call otherwise.
    fn answered(launch: &Launch) -> bool {
        let mut host = launch.host();
        match printed(&mut host, &key(KEY)) {
            (value, 0) => {
                assert_eq!(value, text("Cheat Permissions"));
                assert_eq!(
                    host.mod_translation(&key(KEY)).as_deref(),
                    Some("Cheat Permissions")
                );
                true
            }
            (_, 1) => {
                assert_eq!(host.mod_translation(&key(KEY)), None);
                false
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_template_takes_strings_only_where_it_names_them() {
        let args = ["a%s".to_owned(), "b".to_owned()];
        for (template, filled) in [
            ("Name: %s", Some("Name: a%s")),
            ("%s, %s!", Some("a%s, b!")),
            // An index does not move the next plain parameter.
            ("%2$s %s %1$s %s", Some("b a%s a%s b")),
            ("none", Some("none")),
            ("%s %s %s", None),
            ("%3$s", None),
            ("%0$s", None),
            ("%99999999999999999999$s", None),
            ("100%%", None),
            ("%d", None),
            ("%1$d", None),
            ("%1s", None),
            ("%", None),
            ("%S", None),
        ] {
            assert_eq!(
                StdHost::filled_translation(template, &args).as_deref(),
                filled,
                "{template}"
            );
        }
        let large = ["a".repeat(32768)];
        assert_eq!(
            StdHost::filled_translation("%1$s%1$s", &large)
                .unwrap()
                .len(),
            65536
        );
        assert_eq!(StdHost::filled_translation("%1$s%1$s!", &large), None);
        // The host's own markers are no text.
        let marker = ["string-builder/1".to_owned()];
        assert_eq!(StdHost::filled_translation("%s", &marker), None);
    }

    /// The template is the component's own, and the host never fills it from its old copy.
    #[test]
    fn a_translation_with_arguments_has_a_template_and_no_text() {
        let Some(compiled) = compiled() else {
            return;
        };
        let mut host = Launch::new(&compiled).host();
        let with = json!({"translate": "demo.name", "with": ["old"], "bold": true});
        let named = crate::runtime::facade_text::from_json(&with);
        assert_eq!(
            host.mod_translation_template(&named).as_deref(),
            Some("Name: %s")
        );
        assert_eq!(printed(&mut host, &named).1, 1);
        for other in [
            json!({"translate": "demo.name", "with": ["old"], "fallback": "F"}),
            json!({"translate": "demo.name", "with": ["old"], "extra": ["a"]}),
            json!({"translate": "demo.absent", "with": ["old"]}),
            json!({"text": "demo.name"}),
        ] {
            let component = crate::runtime::facade_text::from_json(&other);
            assert_eq!(host.mod_translation_template(&component), None, "{other}");
        }
        assert_eq!(host.mod_translation_template(&text("demo.name")), None);
        let unproved = Launch::new(&compiled).with("demo/Prints", CONTENTS).host();
        assert_eq!(unproved.mod_translation_template(&named), None);
        host.withdraw_server_mod_language();
        assert_eq!(host.mod_translation_template(&named), None);
    }

    #[test]
    fn a_servers_translation_is_the_text_of_the_mods_file() {
        let Some(compiled) = compiled() else {
            return;
        };
        let launch = Launch::new(&compiled);
        assert!(answered(&launch));
        let mut host = launch.host();
        for other in [
            // The vanilla table's.
            key("demo.absent"),
            // A template with a parameter.
            key("demo.name"),
            crate::runtime::facade_text::from_json(&json!({"translate": KEY, "fallback": "F"})),
            crate::runtime::facade_text::from_json(&json!({"translate": KEY, "with": ["a"]})),
            crate::runtime::facade_text::from_json(&json!({"translate": KEY, "extra": ["a"]})),
            crate::runtime::facade_text::from_json(&json!({"text": "a", "extra": [{"translate": KEY}]})),
        ] {
            assert_eq!(printed(&mut host, &other).1, 1, "{other:?}");
        }
        // A style is not printed.
        let styled = crate::runtime::facade_text::from_json(&json!({"translate": KEY, "bold": true}));
        assert_eq!(printed(&mut host, &styled), (text("Cheat Permissions"), 0));
    }

    #[test]
    fn the_servers_language_has_the_mods_keys() {
        let Some(compiled) = compiled() else {
            return;
        };
        let get = call(LANGUAGE, "getInstance", "()Lnet/minecraft/locale/Language;");
        let has = call(LANGUAGE, "has", "(Ljava/lang/String;)Z");
        let mut host = Launch::new(&compiled).host();
        let language = host.client_invoke(&get, &[]).unwrap().unwrap();
        for there in [KEY, "demo.name"] {
            assert_eq!(
                host.client_call(&has, &language, &[text(there)])
                    .unwrap()
                    .unwrap(),
                Value::Int(1)
            );
        }
        // Not decided here, so left to the counted answer.
        for args in [text("demo.absent"), Value::Ref(None)] {
            assert!(host.client_call(&has, &language, &[args]).is_none());
        }
        let other = call(
            LANGUAGE,
            "getOrDefault",
            "(Ljava/lang/String;)Ljava/lang/String;",
        );
        assert!(host.client_call(&other, &language, &[text(KEY)]).is_none());
        // Unmodelled methods on the handle stay counted, as they were on the placeholder.
        let before = host.unknown_host_call_count();
        let _ = host.invoke_instance(&other, &language, &[text(KEY)]);
        assert_eq!(host.unknown_host_call_count(), before + 1);
        // Another language may be the current one after a counted `inject`.
        let inject = call(
            LANGUAGE,
            "inject",
            crate::runtime::default_language::INJECT_DESCRIPTOR,
        );
        host.unknown_host_call(&inject).unwrap();
        assert!(host.client_invoke(&get, &[]).is_none());
        assert_eq!(printed(&mut host, &key(KEY)).1, 1);
    }

    #[test]
    fn an_unproved_server_keeps_the_text_counted() {
        let Some(compiled) = compiled() else {
            return;
        };
        let launch = || Launch::new(&compiled);
        assert!(answered(&launch()));
        assert!(!answered(&Launch {
            side: "CLIENT",
            ..launch()
        }));
        assert!(!answered(&Launch {
            real: false,
            ..launch()
        }));
        assert!(!answered(&Launch {
            uninjected: false,
            ..launch()
        }));
        // Without Fabric's Mixin the files are not read.
        let mut without = launch();
        without.rows.retain(|(mixin, _)| mixin != FABRIC_MIXIN);
        assert!(!answered(&without));
        for (mixin, target) in [
            ("demo/Wraps", LANGUAGE),
            ("demo/Table", READERS[0]),
            ("demo/Prints", CONTENTS),
            ("demo/Text", COMPONENT),
            // Mixins the selection has not, on mod classes and on a game class.
            ("demo/Unseen", FILES),
            ("demo/Unseen", NAMESPACES),
            ("demo/CollidingNamespaceInvoker", NAMESPACES),
            ("demo/Unseen", GSON[1]),
            ("demo/Unseen", "net/minecraft/server/packs/PackType"),
        ] {
            assert!(!answered(&launch().with(mixin, target)), "{mixin} {target}");
        }
        for class in [LANGUAGE, FILES, NAMESPACES, CONTENTS, COMPONENT] {
            let more = vec![format!("?\t{class}")];
            assert!(!answered(&Launch { more, ..launch() }), "{class}");
        }
        for class in FABRIC_API_CLASSES.map(|(class, _)| class) {
            let edited = vec![class];
            assert!(!answered(&Launch { edited, ..launch() }), "{class}");
        }
        assert!(!answered(&Launch {
            opaque: Some(FABRIC_MIXIN),
            ..launch()
        }));
        // Without any invoker Mixin on ModNioPackResources, Fabric API alone still answers.
        let mut alone = launch();
        alone
            .rows
            .retain(|(mixin, _)| mixin != "demo/PureNamespaceInvoker");
        assert!(answered(&alone));

        // A mod with its own Gson may read the files in another way.
        for class in [GSON[1], LANGUAGE] {
            let own = jar(&[(&format!("{class}.class"), &compiled[class])]);
            assert!(ModLanguage::known(&[own], &[]).unwrap_err().contains(class));
        }

        let mut late = launch().host();
        late.note_late_selection();
        assert_eq!(printed(&mut late, &key(KEY)).1, 1);
        let mut withdrawn = launch().host();
        withdrawn.withdraw_server_mod_language();
        assert_eq!(printed(&mut withdrawn, &key(KEY)).1, 1);
    }

    #[test]
    fn b10_gson_helper_shadow_or_mixin_closes_server_language() {
        const GSON_HELPER: &str = "net/minecraft/util/GsonHelper";
        let Some(compiled) = compiled() else {
            return;
        };
        let Some(extra) = javac(
            "server-language-b10",
            &[
                (
                    "net/minecraft/util/GsonHelper.java",
                    "package net.minecraft.util; public class GsonHelper {}",
                ),
                (
                    "demo/GsonHelperMixin.java",
                    "package demo; import org.spongepowered.asm.mixin.*; \
                     import org.spongepowered.asm.mixin.injection.*; \
                     import org.spongepowered.asm.mixin.injection.callback.*; \
                     @Mixin(targets = \"net.minecraft.util.GsonHelper\") public class GsonHelperMixin { \
                       @Inject(method = \"convertToString\", at = @At(\"HEAD\")) private static void h(CallbackInfo ci) {} }",
                ),
            ],
        ) else {
            return;
        };
        // Negative twin: without GsonHelper shadow or Mixin, server language answers cleanly.
        assert!(answered(&Launch::new(&compiled)));
        // Offending 1: mod jar shadowing net/minecraft/util/GsonHelper must be rejected.
        let shadowed = jar(&[("net/minecraft/util/GsonHelper.class", &extra[GSON_HELPER])]);
        assert!(
            ModLanguage::known(&[shadowed], &[])
                .unwrap_err()
                .contains(GSON_HELPER)
        );
        // Offending 2: Mixin targeting net/minecraft/util/GsonHelper must close mod_language_exact.
        let mut with_mixin = Launch::new(&compiled);
        with_mixin.compiled.insert(
            "demo/GsonHelperMixin".into(),
            extra["demo/GsonHelperMixin"].clone(),
        );
        with_mixin = with_mixin.with("demo/GsonHelperMixin", GSON_HELPER);
        assert!(!answered(&with_mixin));
    }

    #[test]
    fn bf7_pure_invoker_mixin_rejects_plugin_default_implements_and_inherited_collision() {
        let Some(compiled) = compiled() else {
            return;
        };
        let Some(extra) = javac(
            "server-language-bf7",
            &[
                (
                    "org/spongepowered/asm/mixin/Interface.java",
                    "package org.spongepowered.asm.mixin; import java.lang.annotation.*; \
                     @Retention(RetentionPolicy.CLASS) public @interface Interface { Class<?> iface(); String prefix(); }",
                ),
                (
                    "org/spongepowered/asm/mixin/Implements.java",
                    "package org.spongepowered.asm.mixin; import java.lang.annotation.*; \
                     @Retention(RetentionPolicy.CLASS) public @interface Implements { Interface[] value(); }",
                ),
                (
                    "demo/Bf7Invokers.java",
                    r#"package demo;
                    import org.spongepowered.asm.mixin.*;
                    import org.spongepowered.asm.mixin.gen.Invoker;
                    @Mixin(targets = "net.fabricmc.fabric.impl.resource.pack.ModNioPackResources")
                    interface DefaultBodyInvoker {
                        @Invoker("readNamespaces")
                        default java.util.Set<String> demo$readWithBody() { return null; }
                    }
                    @Mixin(targets = "net.fabricmc.fabric.impl.resource.pack.ModNioPackResources")
                    @Implements(@Interface(iface = Runnable.class, prefix = "demo$"))
                    interface SoftImplementsInvoker {
                        @Invoker("readNamespaces")
                        java.util.Set<String> demo$call();
                    }
                    @Mixin(targets = "net.fabricmc.fabric.impl.resource.pack.ModNioPackResources")
                    interface InheritedObjectCollisionInvoker {
                        @Invoker("readNamespaces")
                        String toString();
                    }
                    @Mixin(targets = "net.fabricmc.fabric.impl.resource.pack.ModNioPackResources")
                    interface InheritedPackCollisionInvoker {
                        @Invoker("readNamespaces")
                        java.util.Optional knownPackInfo();
                    }
                    @Mixin(targets = "net.fabricmc.fabric.impl.resource.pack.ModNioPackResources")
                    interface PluginConfigInvoker {
                        @Invoker("readNamespaces")
                        java.util.Set<String> demo$fromPluginConfig();
                    }
                    @Mixin(targets = "net.fabricmc.fabric.impl.resource.pack.ModNioPackResources")
                    interface RefmapConfigInvoker {
                        @Invoker("readNamespaces")
                        java.util.Set<String> demo$fromRefmapConfig();
                    }"#,
                ),
            ],
        ) else {
            return;
        };
        let digests: Vec<(&'static str, String)> = FABRIC_API_CLASSES
            .iter()
            .map(|(class, _)| {
                let digest = sha256(&compiled[*class])
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect();
                (*class, digest)
            })
            .collect();
        let known: Vec<(&'static str, &str)> = digests
            .iter()
            .map(|(class, digest)| (*class, digest.as_str()))
            .collect();
        let build_lang = |mixin_name: &str, config_json: &str| {
            let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
            let mut add = |name: &str, bytes: &[u8]| {
                zip.start_file(name, zip::write::SimpleFileOptions::default())
                    .unwrap();
                zip.write_all(bytes).unwrap();
            };
            for (c, _) in FABRIC_API_CLASSES {
                add(&format!("{c}.class"), &compiled[c]);
            }
            add(&format!("{mixin_name}.class"), &extra[mixin_name]);
            add(
                "fabric.mod.json",
                br#"{"schemaVersion":1,"id":"demo","version":"1","mixins":["demo.mixins.json"]}"#,
            );
            add("demo.mixins.json", config_json.as_bytes());
            let j = NativeJar::from_bytes(&zip.finish().unwrap().into_inner()).unwrap();
            ModLanguage::known(&[j], &known).unwrap()
        };
        let plain_cfg =
            |simple: &str| format!(r#"{{"required":true,"package":"demo","mixins":["{simple}"]}}"#);
        // Offending cases: default body, @Implements, inherited Object.toString,
        // inherited PackResources.knownPackInfo, config plugin, and config refmap must all fail.
        for (name, cfg) in [
            ("demo/DefaultBodyInvoker", plain_cfg("DefaultBodyInvoker")),
            ("demo/SoftImplementsInvoker", plain_cfg("SoftImplementsInvoker")),
            (
                "demo/InheritedObjectCollisionInvoker",
                plain_cfg("InheritedObjectCollisionInvoker"),
            ),
            (
                "demo/InheritedPackCollisionInvoker",
                plain_cfg("InheritedPackCollisionInvoker"),
            ),
            (
                "demo/PluginConfigInvoker",
                r#"{"required":true,"package":"demo","plugin":"demo.EditPlugin","mixins":["PluginConfigInvoker"]}"#.to_owned(),
            ),
            (
                "demo/RefmapConfigInvoker",
                r#"{"required":true,"package":"demo","refmap":"demo.refmap.json","mixins":["RefmapConfigInvoker"]}"#.to_owned(),
            ),
        ] {
            let lang = build_lang(name, &cfg);
            assert!(
                !lang.is_pure_namespace_invoker(name),
                "BF7: {name} must not be accepted as a pure namespace invoker"
            );
        }
    }
}

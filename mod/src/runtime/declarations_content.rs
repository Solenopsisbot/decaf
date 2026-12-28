//! Typed content declarations the interpreter derives from builder chains and
//! from the jar's own data files, beside the item and block inference in
//! `StdHost::inferred_declaration`.
//!
//! * **Data components.** `DataComponentType.builder()` is a fluent game
//!   object the interpreter answers itself. Each setter it sees
//!   (`persistent`, `networkSynchronized`, `cacheEncoding`, `ignoreSwapAnimation`) is reported to the
//!   host as a [`ContentBuilderEvent`], so when the built type is registered
//!   into `minecraft:data_component_type` the host attaches a
//!   `Custom { kind: "data_component" }` declaration naming those flags.
//! * **Attachments.** Fabric's `AttachmentRegistry` registers by itself, with no
//!   `Registry.register` call: `create`, `createPersistent`, `createDefaulted`,
//!   `create(id, Consumer<Builder>)` (the consumer runs on a builder) and
//!   `builder()...buildAndRegister(id)` each become one
//!   `fabric:attachment_type` row with a `Custom { kind: "attachment" }`
//!   declaration.
//! * **Data recipes.** A jar's `data/<ns>/recipe/<path>.json` files load like a
//!   datapack's: each becomes a `minecraft:recipe` row with a
//!   [`RegistryDeclaration::Recipe`], appended to the jar's metadata
//!   declarations ([`with_data_recipes`]).
//!
//! Data-component types retain explicit codec inputs by identity. The declaration
//! also keeps a label (for an unmodelled codec, its declared type). A null input
//! clears any previous input and remains a declaration flag. NeoForge's
//! `DeferredRegister.DataComponents` and `AttachmentType` register through
//! suppliers the deferred register never runs, so they stay opaque rows.
use super::*;

/// Which builder a [`ContentBuilderEvent`] belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContentBuilderKind {
    DataComponent,
    Attachment,
}

/// One builder step the interpreter answered itself, for the host's
/// declaration table. A host that keeps none ignores it.
#[derive(Debug, Clone, PartialEq)]
pub enum ContentBuilderEvent {
    /// `builder` set `flag` (a declaration property name); `codec` is the
    /// codec argument's label when it had one.
    Flag {
        kind: ContentBuilderKind,
        builder: String,
        flag: &'static str,
        codec: Option<String>,
        predicate: Option<String>,
    },
    /// A data-component builder built the type `built`.
    Built { builder: String, built: String },
    /// The persistent codec object, used by `dfu_codec::encode_value_nbt`. A null input
    /// clears the previous object. `Flag` carries only the printable label.
    PersistentCodec { builder: String, codec: Value },
    /// The explicit network codec. When absent, the builder may derive one at build time.
    NetworkCodec { builder: String, codec: Value },
    /// A counted setter has no known input. Invalidate just that slot,
    /// even when the caller ignores the result and reuses the receiver.
    /// `present`: the argument is known not to be null (`present_codec`).
    CountedCodec {
        builder: String,
        network: bool,
        present: bool,
    },
    /// An attachment type was registered under `id`, with the flags of
    /// `builder` (if one was used) and `preset` on top.
    RegisterAttachment {
        builder: Option<String>,
        id: String,
        value: Value,
        preset: Vec<&'static str>,
        codec: Option<String>,
    },
}

/// The flags one builder collected.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct BuilderFlags {
    flags: BTreeSet<&'static str>,
    codec: Option<String>,
    predicate: Option<String>,
}

impl BuilderFlags {
    /// The declaration properties: each flag `true`, and the codec label.
    fn properties(&self) -> BTreeMap<String, String> {
        let mut out: BTreeMap<String, String> = self
            .flags
            .iter()
            .map(|flag| ((*flag).to_owned(), "true".to_owned()))
            .collect();
        if let Some(codec) = &self.codec {
            out.insert("codec".into(), codec.clone());
        }
        out
    }
}

/// The most builders and built types one host remembers. A bootstrap builds
/// a few dozen; past the bound a builder is simply not typed.
const MAX_CONTENT_BUILDERS: usize = 4096;
/// A codec label longer than this is not kept.
const MAX_CODEC_LABEL: usize = 256;
/// The data recipes one jar contributes, and the bytes one may have.
pub(crate) const MAX_DATA_RECIPES: usize = 4096;
const MAX_DATA_RECIPE_BYTES: u64 = 64 * 1024;

/// The host's view of the content builders it was told about.
#[derive(Debug, Clone, Default)]
pub(crate) struct ContentBuilders {
    builders: BTreeMap<String, BuilderFlags>,
    components: BTreeMap<String, BuilderFlags>,
    // Keep each input by identity. A later setter on a reused builder cannot change a built type.
    builder_codecs: BTreeMap<String, ComponentCodecs>,
    component_codecs: BTreeMap<String, ComponentCodecs>,
}

#[derive(Debug, Clone, Default)]
struct ComponentCodecs {
    persistent: Option<Value>,
    network: Option<Value>,
    persistent_unknown: bool,
    network_unknown: bool,
    /// The unknown persistent codec is not null.
    persistent_present: bool,
}

impl ContentBuilders {
    pub(crate) fn root_texts<'a>(&'a self, out: &mut Vec<&'a str>) {
        for (key, flags) in self.builders.iter().chain(self.components.iter()) {
            out.push(key.as_str());
            if let Some(codec) = &flags.codec {
                out.push(codec.as_str());
            }
            if let Some(predicate) = &flags.predicate {
                out.push(predicate.as_str());
            }
        }
        for (key, codecs) in self
            .builder_codecs
            .iter()
            .chain(self.component_codecs.iter())
        {
            out.push(key.as_str());
            for codec in codecs.persistent.iter().chain(&codecs.network) {
                crate::runtime::heap::visit_value_texts(codec, |t| out.push(t));
            }
        }
    }

    /// Apply one event; an attachment registration answers the row to record.
    pub(crate) fn note(&mut self, event: ContentBuilderEvent) -> Option<RegistryEntry> {
        match event {
            ContentBuilderEvent::Flag {
                builder,
                flag,
                codec,
                predicate,
                kind,
            } => {
                if self.builders.len() >= MAX_CONTENT_BUILDERS
                    && !self.builders.contains_key(&builder)
                {
                    return None;
                }
                let flags = self.builders.entry(builder).or_default();
                flags.flags.insert(flag);
                if codec.is_some()
                    || (kind == ContentBuilderKind::DataComponent && flag == "persistent")
                {
                    flags.codec = codec;
                }
                if predicate.is_some() {
                    flags.flags.insert("sync_predicate");
                    flags.predicate = predicate;
                }
                None
            }
            ContentBuilderEvent::Built { builder, built } => {
                if self.components.len() < MAX_CONTENT_BUILDERS {
                    let flags = self.builders.get(&builder).cloned().unwrap_or_default();
                    if let Some(codec) = self.builder_codecs.get(&builder) {
                        self.component_codecs.insert(built.clone(), codec.clone());
                    }
                    self.components.insert(built, flags);
                }
                None
            }
            ContentBuilderEvent::PersistentCodec { builder, codec } => {
                if matches!(codec, Value::Ref(None))
                    && let Some(flags) = self.builders.get_mut(&builder)
                {
                    flags.flags.remove("persistent");
                    flags.codec = None;
                }
                if let Some(codecs) = self.inputs_mut(builder) {
                    codecs.persistent_unknown = false;
                    codecs.persistent_present = false;
                    codecs.persistent = (!matches!(codec, Value::Ref(None))).then_some(codec);
                }
                None
            }
            ContentBuilderEvent::NetworkCodec { builder, codec } => {
                if matches!(codec, Value::Ref(None))
                    && let Some(flags) = self.builders.get_mut(&builder)
                {
                    flags.flags.remove("network");
                }
                if let Some(codecs) = self.inputs_mut(builder) {
                    codecs.network_unknown = false;
                    codecs.network = (!matches!(codec, Value::Ref(None))).then_some(codec);
                }
                None
            }
            ContentBuilderEvent::CountedCodec {
                builder,
                network,
                present,
            } => {
                // Preserve uncertainty even on the first setter. Snapshots made
                // before this call and the other input are still authoritative.
                if let Some(flags) = self.builders.get_mut(&builder) {
                    flags
                        .flags
                        .remove(if network { "network" } else { "persistent" });
                    if !network {
                        flags.codec = None;
                    }
                }
                if let Some(inputs) = self.inputs_mut(builder) {
                    if network {
                        inputs.network = None;
                        inputs.network_unknown = true;
                    } else {
                        inputs.persistent = None;
                        inputs.persistent_unknown = true;
                        inputs.persistent_present = present;
                    }
                }
                None
            }
            ContentBuilderEvent::RegisterAttachment {
                builder,
                id,
                value,
                preset,
                codec,
            } => {
                let mut flags = builder
                    .and_then(|builder| self.builders.get(&builder).cloned())
                    .unwrap_or_default();
                flags.flags.extend(preset);
                if codec.is_some() {
                    flags.codec = codec;
                }
                Some(RegistryEntry {
                    registry: ATTACHMENT_REGISTRY.into(),
                    id,
                    value,
                    declaration: Some(RegistryDeclaration::Custom {
                        kind: "attachment".into(),
                        properties: flags.properties(),
                    }),
                })
            }
        }
    }

    fn inputs_mut(&mut self, builder: String) -> Option<&mut ComponentCodecs> {
        if self.builder_codecs.len() >= MAX_CONTENT_BUILDERS
            && !self.builder_codecs.contains_key(&builder)
        {
            return None;
        }
        Some(self.builder_codecs.entry(builder).or_default())
    }

    // The stream codec wins. Otherwise build requires a non-null
    // persistent codec for the implicit network adapter.
    pub(crate) fn buildable(&self, builder: &str) -> Option<bool> {
        let Some(inputs) = self.builder_codecs.get(builder) else {
            return (self.builder_codecs.len() < MAX_CONTENT_BUILDERS).then_some(false);
        };
        if inputs.network.is_some() || inputs.persistent.is_some() || inputs.persistent_present {
            Some(true)
        } else if inputs.network_unknown || inputs.persistent_unknown {
            None
        } else {
            Some(false)
        }
    }

    /// Get only explicit, non-null inputs of a type this host actually built. A cached
    /// persistent codec can be a wrapper and an implicit network codec a new adapter.
    pub(crate) fn component_getter(&self, r: &MethodRef, receiver: &Value) -> Option<Value> {
        if r.owner != COMPONENT_TYPE {
            return None;
        }
        let key = jar_object::object_key(receiver)?;
        let flags = &self.components.get(key)?.flags;
        if !flags.contains("persistent") && !flags.contains("network") {
            return None;
        }
        let codecs = self.component_codecs.get(key)?;
        match (r.name.as_str(), r.descriptor.as_str()) {
            ("codec" | "codecOrThrow", "()Lcom/mojang/serialization/Codec;")
                if !flags.contains("cache_encoding") =>
            {
                codecs.persistent.clone()
            }
            ("streamCodec", "()Lnet/minecraft/network/codec/StreamCodec;") => {
                codecs.network.clone()
            }
            ("ignoreSwapAnimation", "()Z")
                if codecs.network.is_some() || codecs.persistent.is_some() =>
            {
                Some(Value::Int(i32::from(
                    flags.contains("ignore_swap_animation"),
                )))
            }
            ("isTransient", "()Z") if codecs.persistent.is_some() => Some(Value::Int(0)),
            _ => None,
        }
    }

    /// The persistent codec of a data component type the interpreter built, when its builder's
    /// `persistent` was given one.
    pub(crate) fn component_codec(&self, built: &str) -> Option<&Value> {
        self.component_codecs.get(built)?.persistent.as_ref()
    }

    /// The declaration a registered data component type carries, when the
    /// interpreter built it.
    pub(crate) fn component_declaration(&self, built: &str) -> Option<RegistryDeclaration> {
        self.components
            .get(built)
            .map(|flags| RegistryDeclaration::Custom {
                kind: "data_component".into(),
                properties: flags.properties(),
            })
    }
}

impl StdHost {
    /// The two explicit inputs of a component builder or built type. The bridge keeps their
    /// corresponding Java objects reachable from the carrier itself, including across a build.
    pub fn data_component_inputs(&self, value: &Value) -> Option<[Option<&Value>; 2]> {
        let key = jar_object::object_key(value)?;
        let codecs = match jar_object::key_class(key)? {
            COMPONENT_BUILDER => self.content_builders.builder_codecs.get(key)?,
            COMPONENT_TYPE => self.content_builders.component_codecs.get(key)?,
            _ => return None,
        };
        Some([codecs.persistent.as_ref(), codecs.network.as_ref()])
    }

    pub(crate) fn registered_component_type(&self, handle: &HostRef) -> bool {
        handle.class() == Some(COMPONENT_TYPE)
            && self.content_builders.components.contains_key(handle.key())
            && matches!(
                self.registration_holding(
                    "minecraft:data_component_type",
                    &Value::Host(handle.clone())
                ),
                Holding::Entry(_)
            )
    }
}

/// The registry name attachment rows are recorded under. Fabric keeps its
/// attachment types in a registry of its own, not a vanilla one.
pub const ATTACHMENT_REGISTRY: &str = "fabric:attachment_type";

const COMPONENT_TYPE: &str = "net/minecraft/core/component/DataComponentType";
const COMPONENT_BUILDER: &str = "net/minecraft/core/component/DataComponentType$Builder";
const ATTACHMENT_REGISTRY_CLASS: &str = "net/fabricmc/fabric/api/attachment/v1/AttachmentRegistry";
const ATTACHMENT_BUILDER: &str = "net/fabricmc/fabric/api/attachment/v1/AttachmentRegistry$Builder";
const ATTACHMENT_TYPE: &str = "net/fabricmc/fabric/api/attachment/v1/AttachmentType";

impl ContentBuilderEvent {
    /// Exact setter slots shared by the interpreter and the bridge's JVM roots.
    /// Whether the counted call `source` answers a codec that is not null, whatever it was called
    /// on. DFU 10.0.21 (`javap`): each of these ends in `new`: `listOf` in a `ListCodec`, the
    /// mappings in `Codec.of`'s `Codec$2`, `MapCodec.codec` in a `MapCodecCodec`. No codec class of
    /// the game overrides one, and an override of a mod's is mod code, which is run and not counted.
    pub(crate) fn present_codec(source: &MethodRef) -> bool {
        source
            .descriptor
            .ends_with(")Lcom/mojang/serialization/Codec;")
            && match source.owner.as_str() {
                "com/mojang/serialization/Codec" => matches!(
                    source.name.as_str(),
                    "listOf" | "xmap" | "comapFlatMap" | "flatComapMap" | "flatXmap"
                ),
                "com/mojang/serialization/MapCodec" => source.name == "codec",
                _ => false,
            }
    }

    pub fn is_codec_setter(r: &MethodRef) -> bool {
        matches!(
            (r.owner.as_str(), r.name.as_str(), r.descriptor.as_str()),
            (
                COMPONENT_BUILDER,
                "persistent",
                "(Lcom/mojang/serialization/Codec;)Lnet/minecraft/core/component/DataComponentType$Builder;"
            ) | (
                COMPONENT_BUILDER,
                "networkSynchronized",
                "(Lnet/minecraft/network/codec/StreamCodec;)Lnet/minecraft/core/component/DataComponentType$Builder;"
            )
        )
    }
}

/// A codec argument's label, printable text naming what the codec is
/// (`host_codec.rs`): an unmodelled codec's declared type
/// (`com/mojang/serialization/Codec`), `CompoundTag.CODEC` as
/// `net/minecraft/nbt/CompoundTag#CODEC`, a modelled node's declared type, a
/// jar's own codec object its `class#n` key. A String is no codec: no label.
fn codec_label(value: Option<&Value>) -> Option<String> {
    let label = crate::runtime::host_codec::codec_label(value?)?;
    (!label.is_empty()
        && label.len() <= MAX_CODEC_LABEL
        && label.bytes().all(|b| b.is_ascii_graphic()))
    .then(|| label.to_owned())
}

/// The `namespace:path` an `Identifier` argument names.
fn identifier_id(value: &Value) -> Option<String> {
    let (namespace, path) = crate::runtime::host_ids::identifier_key(value)?.split_once(':')?;
    (!namespace.is_empty() && !path.is_empty()).then(|| format!("{namespace}:{path}"))
}

impl<H: Host> Runtime<'_, H> {
    /// Answer the data-component and attachment builder surface, reporting
    /// each step to the host. Every other call answers `None`.
    pub(crate) fn content_builder_call(
        &mut self,
        r: &MethodRef,
        receiver: Option<&Value>,
        args: &[Value],
    ) -> Result<Option<Value>, NativeError> {
        let ret = return_desc(&r.descriptor);
        match r.owner.as_str() {
            COMPONENT_TYPE
                if r.name == "builder"
                    && receiver.is_none()
                    && args.is_empty()
                    && r.descriptor
                        == "()Lnet/minecraft/core/component/DataComponentType$Builder;" =>
            {
                Ok(Some(self.new_object(COMPONENT_BUILDER)))
            }
            COMPONENT_BUILDER => {
                let Some(value @ Value::Host(handle)) = receiver else {
                    return Ok(None);
                };
                if handle.kind() != HostKind::JarObject || handle.class() != Some(COMPONENT_BUILDER)
                {
                    return Ok(None);
                }
                let builder = handle.key().to_owned();
                let flag = match (r.name.as_str(), r.descriptor.as_str(), args) {
                    ("build", "()Lnet/minecraft/core/component/DataComponentType;", []) => {
                        match self.host.component_buildable(&builder) {
                            Some(true) => {}
                            Some(false) => {
                                return Err(NativeError::UncaughtException {
                                    class: "java/lang/NullPointerException".into(),
                                    message: Some("Missing Codec for component".into()),
                                    frame: None,
                                });
                            }
                            None => return self.host.unknown_operand_call(r).map(Some),
                        }
                        let built = self.new_object(COMPONENT_TYPE);
                        if let Some(marker) = jar_object::object_key(&built) {
                            self.host.note_content_builder(ContentBuilderEvent::Built {
                                builder,
                                built: marker.to_owned(),
                            });
                        }
                        return Ok(Some(built));
                    }
                    (
                        "persistent",
                        "(Lcom/mojang/serialization/Codec;)Lnet/minecraft/core/component/DataComponentType$Builder;",
                        [codec @ (Value::Host(_) | Value::Ref(None))],
                    ) => {
                        refuse_unknown_value(codec)?;
                        self.host
                            .note_content_builder(ContentBuilderEvent::PersistentCodec {
                                builder: builder.clone(),
                                codec: codec.clone(),
                            });
                        "persistent"
                    }
                    (
                        "networkSynchronized",
                        "(Lnet/minecraft/network/codec/StreamCodec;)Lnet/minecraft/core/component/DataComponentType$Builder;",
                        [codec @ (Value::Host(_) | Value::Ref(None))],
                    ) => {
                        refuse_unknown_value(codec)?;
                        self.host
                            .note_content_builder(ContentBuilderEvent::NetworkCodec {
                                builder: builder.clone(),
                                codec: codec.clone(),
                            });
                        "network"
                    }
                    (
                        "cacheEncoding",
                        "()Lnet/minecraft/core/component/DataComponentType$Builder;",
                        [],
                    ) => "cache_encoding",
                    (
                        "ignoreSwapAnimation",
                        "()Lnet/minecraft/core/component/DataComponentType$Builder;",
                        [],
                    ) => "ignore_swap_animation",
                    _ => return Ok(None),
                };
                if matches!(args, [Value::Ref(None)]) {
                    return Ok(Some(value.clone()));
                }
                self.host.note_content_builder(ContentBuilderEvent::Flag {
                    kind: ContentBuilderKind::DataComponent,
                    builder,
                    flag,
                    codec: (flag == "persistent")
                        .then(|| codec_label(args.first()))
                        .flatten(),
                    predicate: None,
                });
                Ok(Some(value.clone()))
            }
            ATTACHMENT_REGISTRY_CLASS => self.attachment_registry_call(r, args),
            ATTACHMENT_BUILDER => {
                let Some(builder) = receiver.and_then(expect_ref).cloned() else {
                    return Ok(None);
                };
                if r.name == "buildAndRegister" {
                    let Some(id) = args.first().and_then(identifier_id) else {
                        return Ok(None);
                    };
                    return Ok(Some(self.register_attachment(
                        Some(builder),
                        id,
                        Vec::new(),
                        None,
                    )));
                }
                if ret != format!("L{ATTACHMENT_BUILDER};") {
                    return Ok(None);
                }
                let flag = match r.name.as_str() {
                    "persistent" => Some("persistent"),
                    "copyOnDeath" => Some("copy_on_death"),
                    "initializer" => Some("initializer"),
                    "syncWith" => Some("synced"),
                    _ => None,
                };
                if let Some(flag) = flag {
                    let codec = (flag == "persistent")
                        .then(|| codec_label(args.first()))
                        .flatten();
                    self.host.note_content_builder(ContentBuilderEvent::Flag {
                        kind: ContentBuilderKind::Attachment,
                        builder: builder.clone(),
                        flag,
                        codec,
                        predicate: None,
                    });
                }
                Ok(Some(crate::runtime::jar_object::stored_value(&builder)))
            }
            _ => Ok(None),
        }
    }

    /// `AttachmentRegistry`'s static surface.
    fn attachment_registry_call(
        &mut self,
        r: &MethodRef,
        args: &[Value],
    ) -> Result<Option<Value>, NativeError> {
        let ret = return_desc(&r.descriptor);
        if r.name == "builder" && ret == format!("L{ATTACHMENT_BUILDER};") {
            return Ok(Some(self.new_object(ATTACHMENT_BUILDER)));
        }
        if ret != format!("L{ATTACHMENT_TYPE};") {
            return Ok(None);
        }
        let Some(id) = args.first().and_then(identifier_id) else {
            return Ok(None);
        };
        let consumer = r.descriptor.contains(";Ljava/util/function/Consumer;)");
        let value = match r.name.as_str() {
            "create" if consumer => {
                // The mod configures a builder in a lambda: run it on one, so
                // its setters reach the host as a chain's would.
                let builder = self.new_object(ATTACHMENT_BUILDER);
                if let Some(callback) = args.get(1) {
                    self.invoke_callback(callback, std::slice::from_ref(&builder))?;
                }
                self.register_attachment(expect_ref(&builder).cloned(), id, Vec::new(), None)
            }
            "create" => self.register_attachment(None, id, Vec::new(), None),
            "createPersistent" => {
                let codec = codec_label(args.get(1));
                self.register_attachment(None, id, vec!["persistent"], codec)
            }
            "createDefaulted" => self.register_attachment(None, id, vec!["initializer"], None),
            _ => return Ok(None),
        };
        Ok(Some(value))
    }

    fn register_attachment(
        &mut self,
        builder: Option<String>,
        id: String,
        preset: Vec<&'static str>,
        codec: Option<String>,
    ) -> Value {
        let value = self.new_object(ATTACHMENT_TYPE);
        self.host
            .note_content_builder(ContentBuilderEvent::RegisterAttachment {
                builder,
                id,
                value: value.clone(),
                preset,
                codec,
            });
        value
    }
}

/// `declarations` with the jar's data recipes appended: every
/// `data/<ns>/recipe/<path>.json` outside the `minecraft` namespace (a mod adds
/// recipes, it does not replace vanilla's) that is a JSON object of at most
/// 64 KiB, as a `minecraft:recipe` row, sorted by id and capped at
/// [`MAX_DATA_RECIPES`]. An id the metadata already declares keeps the
/// metadata row, and a file that does not parse is skipped, as vanilla's
/// recipe manager logs and goes on.
pub(crate) fn with_data_recipes<R: std::io::Read + std::io::Seek>(
    zip: &mut zip::ZipArchive<R>,
    mut declarations: Vec<RegistryEntry>,
) -> Vec<RegistryEntry> {
    let declared: BTreeSet<String> = declarations.iter().map(RegistryEntry::key).collect();
    let mut names: Vec<(String, String)> = zip
        .file_names()
        .filter_map(Result::ok)
        .filter_map(|name| Some((recipe_id(&name)?, name.to_string())))
        .filter(|(id, _)| !declared.contains(&format!("minecraft:recipe/{id}")))
        .collect();
    names.sort();
    names.dedup_by(|a, b| a.0 == b.0);
    let mut added = 0;
    for (id, name) in names {
        if added >= MAX_DATA_RECIPES {
            break;
        }
        let Ok(mut file) = zip.by_name(&name) else {
            continue;
        };
        if file.size() > MAX_DATA_RECIPE_BYTES {
            continue;
        }
        let mut bytes = Vec::new();
        if std::io::Read::read_to_end(
            &mut std::io::Read::take(&mut file, MAX_DATA_RECIPE_BYTES + 1),
            &mut bytes,
        )
        .is_err()
            || bytes.len() as u64 > MAX_DATA_RECIPE_BYTES
        {
            continue;
        }
        let Ok(value) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
            continue;
        };
        if !value.is_object() {
            continue;
        }
        let Ok(json) = serde_json::to_string(&value) else {
            continue;
        };
        declarations.push(RegistryEntry::typed(
            "minecraft:recipe",
            id,
            RegistryDeclaration::Recipe { json },
        ));
        added += 1;
    }
    declarations
}

/// The recipe id a jar entry is, `ns:path` for `data/<ns>/recipe/<path>.json`,
/// when both parts are valid resource-location text and `ns` is not vanilla's.
fn recipe_id(name: &str) -> Option<String> {
    let rest = name.strip_prefix("data/")?;
    let (namespace, rest) = rest.split_once('/')?;
    let path = rest.strip_prefix("recipe/")?.strip_suffix(".json")?;
    let namespace_ok = !namespace.is_empty()
        && namespace
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_.-".contains(&b));
    let path_ok = !path.is_empty()
        && path
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..")
        && path
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_./-".contains(&b));
    (namespace_ok && path_ok && namespace != "minecraft").then(|| format!("{namespace}:{path}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_mod_namespace_recipe_files_are_recipe_ids() {
        assert_eq!(
            recipe_id("data/ruby/recipe/tools/pick.json").as_deref(),
            Some("ruby:tools/pick")
        );
        for name in [
            "data/minecraft/recipe/stick.json",
            "data/ruby/recipes/pick.json",
            "data/ruby/recipe/Pick.json",
            "data/ruby/recipe/pick.txt",
            "data/ruby/recipe/../pick.json",
            "data/ruby/advancement/recipe/pick.json",
            "assets/ruby/recipe/pick.json",
        ] {
            assert_eq!(recipe_id(name), None, "{name}");
        }
    }

    #[test]
    fn an_attachment_row_joins_builder_flags_and_its_preset() {
        let mut builders = ContentBuilders::default();
        builders.note(ContentBuilderEvent::Flag {
            kind: ContentBuilderKind::Attachment,
            builder: "b#1".into(),
            flag: "copy_on_death",
            codec: None,
            predicate: None,
        });
        let row = builders
            .note(ContentBuilderEvent::RegisterAttachment {
                builder: Some("b#1".into()),
                id: "ruby:mana".into(),
                value: Value::Ref(Some("t#2".into())),
                preset: vec!["persistent"],
                codec: Some("codec#3".into()),
            })
            .unwrap();
        assert_eq!(row.registry, ATTACHMENT_REGISTRY);
        let Some(RegistryDeclaration::Custom { kind, properties }) = row.declaration else {
            panic!("an attachment row is typed");
        };
        assert_eq!(kind, "attachment");
        let keys: Vec<(&str, &str)> = properties
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        assert_eq!(
            keys,
            [
                ("codec", "codec#3"),
                ("copy_on_death", "true"),
                ("persistent", "true")
            ]
        );
    }
}

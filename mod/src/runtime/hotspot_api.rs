//! The game/loader models behind a resolved shim member. A session borrows the
//! seeded host exclusively and keeps its interpreter heap live across native
//! calls. Class initialization, handle allocation, and counted answers all
//! belong to that same runtime. There is no JVM or JNI dependency here.

mod block_item_state;
pub mod blocks;
pub(crate) mod category_extension;
mod own_tag_ints;
mod particles;
mod place_settings;
mod vec3;
pub use block_item_state::block_item_state_with;
pub use category_extension::CategoryWrite;
pub use own_tag_ints::own_custom_data;
pub use particles::{FABRIC_SIMPLE_PARTICLE, fabric_simple_particle};
#[cfg(test)]
pub(crate) use place_settings::open as place_settings_open;
#[cfg(test)]
pub(crate) use vec3::CICADA_SHA256 as CICADA_VEC3_SHA256;

use super::*;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

impl StdHost {
    /// A null argument denotes only the adjoining DetectedVersion.BUILT_IN.name() read.
    /// For dataVersion().version(), require the actual seeded current version. A fresh
    /// detection can read another resource and a textual handle has no live payload.
    pub fn exact_version_query(&self, current: Option<&Value>) -> bool {
        const SHARED: &str = crate::runtime::graph_mixins::SHARED_CONSTANTS;
        // Only these two answers may rest on the pinned proof (graph_mixins.rs, "Version Mixins").
        let exact = |name: &str, descriptor: &str| {
            self.game_method_exact_beside(SHARED, name, descriptor, &|mixin| {
                self.version_mixin_proven(mixin)
            })
        };
        if self.game_version.as_deref() != Some("26.3")
            || !matches!(self.game_mixins(), GameMixins::Selected(_))
            || [
                "net/minecraft/DetectedVersion",
                "net/minecraft/WorldVersion",
                "net/minecraft/WorldVersion$Simple",
                "net/minecraft/world/level/storage/DataVersion",
                "net/minecraft/server/packs/metadata/pack/PackFormat",
            ]
            .iter()
            .any(|owner| self.entity_owner_hooked(owner))
            || self.entity_mixins(SHARED).is_none_or(|edits| {
                edits
                    .iter()
                    .any(|edit| !self.mixin_plugin_edits_harmless(&edit.summary.mixin))
            })
            || !exact("getProtocolVersion", "()I")
        {
            return false;
        }
        match current {
            None => true,
            // The game detects its version after `preLaunch`: until then
            // `getCurrentVersion` throws on both sides.
            Some(_) if self.before_bootstrap() => false,
            Some(Value::Host(handle)) => {
                handle.kind() == HostKind::WorldVersion
                    && matches!(handle.held(), [Value::Ref(Some(name))] if name == "26.3")
                    && exact("getCurrentVersion", "()Lnet/minecraft/WorldVersion;")
                    && exact("tryDetectVersion", "()V")
                    && exact("setVersion", "(Lnet/minecraft/WorldVersion;)V")
            }
            _ => false,
        }
    }

    /// Components for an immediate WorldVersion.packVersion query. The bridge proves
    /// the PackType constant before decoding it. No PackFormat reference is
    /// created, since the SDK specifies the values but not their object identity.
    pub fn world_pack_format(&self, version: &Value, pack: &Value) -> Option<(i32, i32)> {
        // Require the host's live payload. A key reconstructed from marker text is
        // not evidence that a WorldVersion came from this host.
        let Value::Host(handle) = version else {
            return None;
        };
        if self.game_version.as_deref() != Some("26.3")
            || handle.kind() != HostKind::WorldVersion
            || !matches!(handle.held(), [Value::Ref(Some(name)), ..] if name == "26.3")
        {
            return None;
        }
        // Sunrise 26.3, sunrise-core/src/version.rs generated from version.json.
        let Value::Ref(Some(pack)) = pack else {
            return None;
        };
        match pack.as_str() {
            "enum/net/minecraft/server/packs/PackType/CLIENT_RESOURCES" => Some((97, 1)),
            "enum/net/minecraft/server/packs/PackType/SERVER_DATA" => Some((121, 0)),
            _ => None,
        }
    }
}

/// How the shim accesses a member. A constructor returns the initialized object
/// (some models replace an uninitialized receiver with a typed handle).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Access {
    Static,
    Virtual,
    Interface,
    Special,
    Constructor,
    GetStatic,
    PutStatic,
    GetField,
    PutField,
}

impl Access {
    /// The invoke opcode the instruction path passes to its taint and counting
    /// helpers. Only the invoke kinds can have a direct model.
    fn invoke_opcode(self) -> u8 {
        match self {
            Self::Virtual => 0xb6,
            Self::Special | Self::Constructor => 0xb7,
            Self::Interface => 0xb9,
            _ => 0xb8,
        }
    }

    fn site(self) -> jdk_call::Site {
        use jdk_call::Site;
        match self {
            Self::Static => Site::Static,
            Self::Virtual => Site::Virtual,
            Self::Interface => Site::Interface,
            Self::Special => Site::Special,
            Self::Constructor => Site::Construct,
            Self::GetStatic => Site::GetStatic,
            Self::PutStatic => Site::PutStatic,
            Self::GetField => Site::GetField,
            Self::PutField => Site::PutField,
        }
    }
}

/// Resolved once when native members are bound. IDs are local to this table,
/// which can be shared by multiple sessions. A stale or foreign ID is an error.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RouteId {
    table: u64,
    index: i32,
}

impl RouteId {
    /// Java int for this route within the table that issued it.
    pub fn index(self) -> i32 {
        self.index
    }
}

struct Route {
    access: Access,
    arguments: usize,
    method: MethodRef,
    /// The site's class name, `horizon/jdk/CallSite$Host<table>_<index>`.
    site_name: Box<str>,
    /// H9 (docs/hotspot/scale.md): the decoded call site, parsed the first time the
    /// general path runs this route. [`Routes::bind`] still builds the site's bytes, so
    /// a member it refuses is the same member, but keeping every parsed site cost a
    /// Fabric pack ~270 MiB and ~1.3 s at start for H3's ~170 000 members, few of which
    /// a pack ever calls.
    site: OnceLock<ClassFile>,
    fast: Option<DirectModel>,
}

impl Route {
    /// The route's decoded call site, built on first use. The same bytes [`Routes::bind`]
    /// checked, so they parse unless the parser itself regressed; that error is the call's.
    fn site(&self) -> Result<&ClassFile, NativeError> {
        if let Some(site) = self.site.get() {
            return Ok(site);
        }
        let m = &self.method;
        let (bytes, _) = jdk_call::build_site(
            &self.site_name,
            self.access.site(),
            &m.owner,
            &m.name,
            &m.descriptor,
        )?;
        let site = ClassFile::parse(&bytes)?;
        Ok(self.site.get_or_init(|| site))
    }
}

/// A dense, immutable-during-execution table of resolved members.
pub struct Routes {
    id: u64,
    entries: Vec<Route>,
}

impl Default for Routes {
    fn default() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        Self {
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            entries: Vec::new(),
        }
    }
}

impl Routes {
    /// Resolve an untrusted JNI int against this table.
    pub fn get(&self, index: i32) -> Option<RouteId> {
        self.entries.get(index as usize)?;
        Some(RouteId {
            table: self.id,
            index,
        })
    }

    /// Bind one method or field, retaining its decoded call site for the full
    /// dispatch path. These private sites consume no process-global JDK sites.
    pub fn bind(&mut self, access: Access, method: MethodRef) -> Result<RouteId, NativeError> {
        let index = i32::try_from(self.entries.len()).map_err(|_| {
            NativeError::Metadata("model route table exceeds Java int range".into())
        })?;
        let id = RouteId {
            table: self.id,
            index,
        };
        // Mixin's refused constant-pool entries are cached by frame class name.
        let name = format!("horizon/jdk/CallSite$Host{}_{}", id.table, index);
        self.entries.push(Route::new(access, method, name)?);
        Ok(id)
    }
}

impl Route {
    /// Check a member and build its call site's bytes, so a member the site cannot express
    /// is refused here, at bind time; the bytes are parsed only when the general path first
    /// needs them (`Route::site`).
    fn new(access: Access, method: MethodRef, name: String) -> Result<Self, NativeError> {
        let descriptor = &method.descriptor;
        let field = matches!(
            access,
            Access::GetField | Access::PutField | Access::GetStatic | Access::PutStatic
        );
        let valid = descriptor_fits_classfile(descriptor)
            && if field {
                valid_field_descriptor(descriptor)
            } else {
                valid_method_descriptor(descriptor)
                    && (method.name == "<init>") == (access == Access::Constructor)
                    && method.name != "<clinit>"
                    && (access != Access::Constructor || return_desc(descriptor) == "V")
            };
        if !valid {
            return Err(NativeError::Metadata(format!(
                "invalid {access:?} member {method:?}"
            )));
        }
        jdk_call::build_site(
            &name,
            access.site(),
            &method.owner,
            &method.name,
            descriptor,
        )?;
        let arguments = match access {
            Access::PutField | Access::PutStatic => 1,
            Access::GetField | Access::GetStatic => 0,
            _ => arg_count(descriptor),
        };
        Ok(Self {
            fast: DirectModel::resolve(access, &method),
            access,
            arguments,
            method,
            site_name: name.into_boxed_str(),
            site: OnceLock::new(),
        })
    }
}

/// The process-wide routes of [`HostContext::call_member`], by access and member. Each has
/// its own site class name (`horizon/jdk/CallSite$Member<n>`), so a Mixin refusal cached by
/// frame class name stays local to that member, as it does for a bound route. The table
/// holds the members the sandbox reaches, a few dozen JDK file members.
fn member_route(access: Access, method: MethodRef) -> Result<Arc<Route>, NativeError> {
    type Table = std::collections::HashMap<(Access, MethodRef), Arc<Route>>;
    static MEMBERS: std::sync::Mutex<Option<Table>> = std::sync::Mutex::new(None);
    let mut members = MEMBERS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let members = members.get_or_insert_with(Table::new);
    if let Some(route) = members.get(&(access, method.clone())) {
        return Ok(Arc::clone(route));
    }
    let name = format!("horizon/jdk/CallSite$Member{}", members.len());
    let route = Arc::new(Route::new(access, method.clone(), name)?);
    members.insert((access, method), Arc::clone(&route));
    Ok(route)
}

// The verifier bounds array dimensions to 255 and the UTF8 entry to a u16.
// Enforce both before handing metadata to the interpreter's descriptor parser.
fn descriptor_fits_classfile(descriptor: &str) -> bool {
    descriptor.len() <= u16::MAX as usize
        && descriptor
            .as_bytes()
            .split(|&b| b != b'[')
            .all(|dims| dims.len() <= 255)
}

/// Exact leaves of the game-model dispatch. These only select an existing
/// model. A path that could call user code, escape a spec or change an array
/// goes through the full interpreter instruction.
#[derive(Clone, Copy)]
enum DirectModel {
    ContentBuilder,
    StringCodec,
    LoadedSpec,
    ShapeUnion,
    /// An `Identifier`'s text accessors and its `fromNamespaceAndPath` factory,
    /// which only the host answers. The invoke instruction reaches the host
    /// after some eighty earlier arms, none of which these members match.
    IdentifierText,
    /// A registry's `containsKey(Identifier)`, which only the host answers.
    RegistryContains,
    /// Fabric Loader's own zero-argument getters, which only the host answers:
    /// `getInstance` and the directory reads on its instance.
    FabricLoader,
    /// `Component.literal(String)` and `Component`/`MutableComponent#getString()`,
    /// answered by `facade_text::invoke_text`.
    ComponentText,
    /// `Vec3i`/`BlockPos`/`MutableBlockPos` coordinate getters (`getX`/`getY`/`getZ`),
    /// on concrete jar-allocated positions (`jar_server_values`) or host `BlockPos` handles.
    Vec3iCoord,
}

impl DirectModel {
    /// Whether the model can count. `Shapes.or` counts a shape it holds no
    /// geometry for, `Component.getString()` counts a translation or cycle, and
    /// the host leaves count whatever the host counts (an identifier or registry
    /// entry it does not model). The others only allocate, read fields/specs or
    /// build a codec.
    fn may_count(self) -> bool {
        matches!(
            self,
            Self::ShapeUnion
                | Self::IdentifierText
                | Self::RegistryContains
                | Self::FabricLoader
                | Self::ComponentText
                | Self::Vec3iCoord
        )
    }

    /// Every internal class name referenced by the route's owner or descriptor,
    /// checked against jar definitions, active mixins, and unloadable targets.
    fn referenced_classes(self, owner: &str) -> &'static [&'static str] {
        match self {
            Self::ContentBuilder => {
                if owner == "net/minecraft/core/component/DataComponentType" {
                    &[
                        "net/minecraft/core/component/DataComponentType",
                        "net/minecraft/core/component/DataComponentType$Builder",
                    ]
                } else {
                    &[
                        "net/fabricmc/fabric/api/attachment/v1/AttachmentRegistry",
                        "net/fabricmc/fabric/api/attachment/v1/AttachmentRegistry$Builder",
                    ]
                }
            }
            Self::StringCodec => &[
                "net/minecraft/network/codec/ByteBufCodecs",
                "net/minecraft/network/codec/StreamCodec",
            ],
            Self::LoadedSpec => &["net/neoforged/neoforge/common/ModConfigSpec"],
            Self::ShapeUnion => &[voxel_shape::SHAPES, voxel_shape::VOXEL_SHAPE],
            Self::IdentifierText => &["net/minecraft/resources/Identifier", "java/lang/String"],
            Self::RegistryContains => &[
                "net/minecraft/core/Registry",
                "net/minecraft/core/DefaultedRegistry",
                "net/minecraft/resources/Identifier",
            ],
            Self::FabricLoader => &["net/fabricmc/loader/api/FabricLoader", "java/nio/file/Path"],
            Self::ComponentText => &[
                "net/minecraft/network/chat/Component",
                "net/minecraft/network/chat/MutableComponent",
                "net/minecraft/network/chat/FormattedText",
                "com/mojang/brigadier/Message",
                "java/lang/String",
            ],
            Self::Vec3iCoord => &[
                "net/minecraft/core/Vec3i",
                "net/minecraft/core/BlockPos",
                "net/minecraft/core/BlockPos$MutableBlockPos",
            ],
        }
    }

    fn resolve(access: Access, m: &MethodRef) -> Option<Self> {
        match (
            access,
            m.owner.as_str(),
            m.name.as_str(),
            m.descriptor.as_str(),
        ) {
            (
                Access::Static,
                "net/minecraft/core/component/DataComponentType",
                "builder",
                "()Lnet/minecraft/core/component/DataComponentType$Builder;",
            )
            | (
                Access::Static,
                "net/fabricmc/fabric/api/attachment/v1/AttachmentRegistry",
                "builder",
                "()Lnet/fabricmc/fabric/api/attachment/v1/AttachmentRegistry$Builder;",
            ) => Some(Self::ContentBuilder),
            (
                Access::Static,
                "net/minecraft/network/codec/ByteBufCodecs",
                "stringUtf8",
                "(I)Lnet/minecraft/network/codec/StreamCodec;",
            ) => Some(Self::StringCodec),
            (Access::Virtual, "net/neoforged/neoforge/common/ModConfigSpec", "isLoaded", "()Z") => {
                Some(Self::LoadedSpec)
            }
            (Access::Static, voxel_shape::SHAPES, "or", voxel_shape::OR_ARRAY_DESC) => {
                Some(Self::ShapeUnion)
            }
            (
                Access::Virtual,
                "net/minecraft/resources/Identifier",
                "getPath" | "getNamespace" | "toString",
                "()Ljava/lang/String;",
            )
            | (
                Access::Static,
                "net/minecraft/resources/Identifier",
                "fromNamespaceAndPath",
                "(Ljava/lang/String;Ljava/lang/String;)Lnet/minecraft/resources/Identifier;",
            ) => Some(Self::IdentifierText),
            (
                // `DefaultedRegistry` is an interface, so the bridge binds it as one.
                Access::Virtual | Access::Interface,
                "net/minecraft/core/Registry" | "net/minecraft/core/DefaultedRegistry",
                "containsKey",
                "(Lnet/minecraft/resources/Identifier;)Z",
            ) => Some(Self::RegistryContains),
            (
                Access::Static,
                "net/fabricmc/loader/api/FabricLoader",
                "getInstance",
                "()Lnet/fabricmc/loader/api/FabricLoader;",
            )
            | (
                Access::Virtual | Access::Interface,
                "net/fabricmc/loader/api/FabricLoader",
                "getGameDir" | "getConfigDir" | "getModsDir",
                "()Ljava/nio/file/Path;",
            ) => Some(Self::FabricLoader),
            (
                Access::Static,
                "net/minecraft/network/chat/Component",
                "literal",
                "(Ljava/lang/String;)Lnet/minecraft/network/chat/MutableComponent;",
            )
            | (
                Access::Virtual | Access::Interface,
                "net/minecraft/network/chat/Component"
                | "net/minecraft/network/chat/MutableComponent",
                "getString",
                "()Ljava/lang/String;",
            ) => Some(Self::ComponentText),
            (
                Access::Virtual,
                "net/minecraft/core/Vec3i"
                | "net/minecraft/core/BlockPos"
                | "net/minecraft/core/BlockPos$MutableBlockPos",
                "getX" | "getY" | "getZ",
                "()I",
            ) => Some(Self::Vec3iCoord),
            _ => None,
        }
    }
}

/// How a bridge reports a failed [`HostContext::call`] to Java.
#[derive(Debug)]
pub enum Failure {
    /// A Java exception the model threw. The mod may catch it, exactly as it
    /// could catch the one the real game throws.
    Throw {
        class: String,
        message: Option<String>,
    },
    /// Decaf can't give the Java answer. The bridge raises `decaf.rt.Refused`,
    /// which the mod must not observe as a modelled result. The error says why.
    Refuse(NativeError),
}

/// Only a factory-built `BlockItemId` retains both typed operands. A handle parsed
/// from marker text has no such provenance, even if it spells the same ids.
/// Pair each interned key with the original identifier for the Java bridge.
pub fn block_item_components(handle: &HostRef) -> Option<[(Value, Value); 2]> {
    if handle.kind() != HostKind::BlockItemId {
        return None;
    }
    if let Some([block, item]) = handle.block_item_keys() {
        return Some([
            (block.clone(), host_ids::key_location(block)?),
            (item.clone(), host_ids::key_location(item)?),
        ]);
    }
    let [block, item] = handle.held() else {
        return None;
    };
    let component = |registry: &str, id: &Value| {
        let text = host_ids::identifier_key(id)?;
        Some((host_ids::resource_key_named(registry, text), id.clone()))
    };
    Some([
        component("minecraft:block", block)?,
        component("minecraft:item", item)?,
    ])
}

/// What `new FileToIdConverter(prefix, extension)` builds, a fresh record each time. The bridge
/// proves that the constructor is vanilla's and keeps the two Java strings itself.
pub fn file_converter(prefix: &str, extension: &str) -> Value {
    crate::runtime::client_reload::converter_of(prefix, extension)
}

/// The `ResourceLoader` a Fabric `ResourceManagerHelper` delegates to; `None` for anything else.
pub fn resource_helper_loader(helper: &Value) -> Option<Value> {
    crate::runtime::client_reload::helper_loader(helper)
}

/// Public ResourceKey.create overload that reads registryName.identifier.
pub const RESOURCE_KEY_CREATE: &str = "(Lnet/minecraft/resources/ResourceKey;Lnet/minecraft/resources/Identifier;)Lnet/minecraft/resources/ResourceKey;";

/// Either `ResourceKey.create`: a call that puts a key in the game's table.
pub fn resource_key_create(r: &MethodRef) -> bool {
    r.owner == host_ids::RESOURCE_KEY
        && r.name == "create"
        && r.descriptor
            .ends_with(")Lnet/minecraft/resources/ResourceKey;")
}

/// 26.3 ResourceKey.cast delegates to isFor, which invokes registry.identifier().
/// TagKey instead compares the reference directly.
pub fn resource_key_registry_test(r: &MethodRef) -> bool {
    r.owner == host_ids::RESOURCE_KEY
        && matches!(
            (r.name.as_str(), r.descriptor.as_str()),
            ("isFor", "(Lnet/minecraft/resources/ResourceKey;)Z")
                | (
                    "cast",
                    "(Lnet/minecraft/resources/ResourceKey;)Ljava/util/Optional;"
                )
        )
}

/// A direct `ResourceKey.create` can be the first intern of a block/item key.
/// Keep its actual argument only for a named key with this exact location.
pub fn block_item_key_matches(key: &Value, id: &Value) -> bool {
    matches!(host_ids::resource_key_parts(key), Some((registry, location))
        if matches!(registry.as_str(), "minecraft:block" | "minecraft:item")
            && host_ids::identifier_key(id) == Some(location.as_str()))
}

/// Whether `key` is the `ResourceKey` named `registry` / `location`.
pub fn names_resource_key(key: &Value, registry: &str, location: &str) -> bool {
    host_ids::resource_key_parts(key).is_some_and(|(root, id)| root == registry && id == location)
}

/// Split a call's error into a Java exception and a refusal. Only
/// [`NativeError::UncaughtException`] is a Java answer.
///
/// [`NativeError::UnknownValueUsed`] (#705) is always a refusal: a model read
/// through, or the call returned, the placeholder of a counted call, so no Java
/// answer exists. Throwing a Java exception for it instead would hand the mod a
/// `catch` path the real game never takes.
/// If `handle` is a static `final` DFU `Codec` constant (from `dfu_codec::static_field` or
/// `vanilla_static`'s `Identifier.CODEC`), returns `(owner, field_name)`.
pub fn dfu_codec_static_constant(handle: &HostRef) -> Option<(String, String)> {
    if let Some(parts) = crate::runtime::dfu_codec::static_constant_parts(handle) {
        return Some(parts);
    }
    if handle.kind() == HostKind::OpaqueCodec
        && let Some((declared, owner, name)) = crate::runtime::host_codec::static_field(handle.key())
        && declared == "com/mojang/serialization/Codec"
        && owner == "net/minecraft/resources/Identifier"
        && name == "CODEC"
    {
        return Some((owner, name));
    }
    None
}

pub fn classify(error: NativeError) -> Failure {
    match error {
        NativeError::UncaughtException { class, message, .. } => Failure::Throw { class, message },
        refused @ NativeError::UnknownValueUsed { .. } => Failure::Refuse(refused),
        other => Failure::Refuse(other),
    }
}

impl Runtime<'_, StdHost> {
    /// Strict per-target allow-list for [`DirectModel`] dispatch.
    ///
    /// Replaces the old whole-runtime `classes.is_empty() && linked.is_empty()`
    /// gate so direct models fire in multi-mod sessions whenever no hook, shape
    /// probe, counted string, or unknown-value observation applies and none of
    /// the classes touched by this route (owner, descriptor types, receiver or
    /// argument runtime class / declared types, or `java/lang/Object`) is
    /// defined in a jar, targeted by an active mixin, or unloadable.
    fn can_direct_dispatch(
        &self,
        route: &Route,
        fast: DirectModel,
        receiver: Option<&Value>,
        args: &[Value],
    ) -> bool {
        if self.modify_hooks.is_some()
            || self.anchor_hooks.is_some()
            || self.invoke_hooks.is_some()
            || self.host.has_retained_shape_probes()
            || receiver.is_some_and(is_shape_probe)
            || args.iter().any(is_shape_probe)
            || (!self.counted_strings.is_empty() && self.contains_counted_string(receiver, args))
            || (self.host.has_unknown_values() && unknown_observation::observes(&route.method))
        {
            return false;
        }
        // Empty-jar fast path (the common Decaf-on-HotSpot `HostSession` case):
        // no jar classes, no linked classes, no mixins, and no unloadable targets.
        if self.classes.is_empty()
            && self.linked.is_empty()
            && self.mixin_index.failed_required_targets.is_empty()
            && !self.has_mixin_package_prefixes()
            && !self.has_game_member_mixins()
        {
            return true;
        }
        let site = route.site_name.as_ref();
        let class_clear = |cls: &str| {
            !self.classes.contains_key(cls)
                && !self.linked.contains_key(cls)
                && !self.mixin_woven_into(cls)
                && !self.is_unloadable_reference(site, cls)
        };
        if !class_clear("java/lang/Object") {
            return false;
        }
        for &cls in fast.referenced_classes(&route.method.owner) {
            if !class_clear(cls) {
                return false;
            }
        }
        for operand in receiver.into_iter().chain(args) {
            if let Value::Host(handle) = operand {
                if let Some(cls) = handle.class()
                    && !class_clear(cls)
                {
                    return false;
                }
                for &cls in handle.declared_types() {
                    if !class_clear(cls) {
                        return false;
                    }
                }
            }
            if let Some(key) = crate::runtime::game_object::handle_key(operand)
                && self
                    .game_handle_types(key)
                    .iter()
                    .any(|cls| !class_clear(cls))
            {
                return false;
            }
        }
        true
    }

    /// The host's answer to a member nothing else models. The session's direct
    /// path runs the instruction's post-dispatch steps around it, so a call that
    /// counts taints and is marked exactly as on the general route.
    fn plain_host_call(
        &mut self,
        m: &MethodRef,
        receiver: Option<&Value>,
        args: &[Value],
    ) -> Result<Value, NativeError> {
        match receiver {
            Some(receiver) => self.invoke_host_instance(m, receiver, args),
            None => self.invoke_host_static(m, args),
        }
    }
}

/// H6 (docs/hotspot/sandbox.md, "File streams"): the `java.io` tables a session keeps for
/// its open streams, readers and writers, by object marker. The interpreter keeps them per
/// execution; a HotSpot stream is a Java object that outlives the session's collection
/// points (a tick boundary, a route bound mid-run), so the session carries them from one
/// runtime to the next. Each object's rows leave with it ([`HostContext::forget_stream`]).
/// Files themselves are host state already (`persist_io_state`).
#[derive(Default)]
struct StreamTables {
    string_readers: BTreeMap<String, String>,
    reader_positions_unknown: BTreeSet<String>,
    io_stream_paths: BTreeMap<String, String>,
    io_stream_wraps: BTreeMap<String, String>,
    io_counted_streams: BTreeSet<String>,
    io_touched_streams: BTreeSet<String>,
    io_channel_streams: BTreeSet<String>,
    io_writers: BTreeMap<String, String>,
    io_closed: BTreeSet<String>,
    io_retired_readers: BTreeSet<String>,
    io_writer_bytes: BTreeMap<String, Vec<u8>>,
    io_stream_positions: BTreeMap<String, usize>,
    io_writer_charsets: BTreeMap<String, String>,
    io_writer_sinks: BTreeMap<String, String>,
    counted_text_objects: BTreeSet<String>,
}

macro_rules! stream_tables {
    ($m:ident) => {
        $m!(
            string_readers,
            reader_positions_unknown,
            io_stream_paths,
            io_stream_wraps,
            io_counted_streams,
            io_touched_streams,
            io_channel_streams,
            io_writers,
            io_closed,
            io_retired_readers,
            io_writer_bytes,
            io_stream_positions,
            io_writer_charsets,
            io_writer_sinks,
            counted_text_objects
        )
    };
}

impl Runtime<'_, StdHost> {
    fn take_stream_tables(&mut self) -> StreamTables {
        macro_rules! take {
            ($($field:ident),*) => {
                StreamTables { $($field: std::mem::take(&mut self.$field)),* }
            };
        }
        stream_tables!(take)
    }

    fn restore_stream_tables(&mut self, tables: StreamTables) {
        macro_rules! restore {
            ($($field:ident),*) => {
                $(self.$field = tables.$field;)*
            };
        }
        stream_tables!(restore);
    }

    /// Persist `static_fields` and `initialized_classes` in place (identical to
    /// `persist_class_state` + `open`), with zero atomic ops when unchanged.
    fn sync_class_state_in_place(&mut self) -> Result<(), NativeError> {
        if Arc::ptr_eq(&self.static_fields, &self.host.persistent_static_fields)
            && Arc::ptr_eq(
                &self.initialized_classes,
                &self.host.persistent_initialized_classes,
            )
            && self.static_fields.len() <= crate::runtime::MAX_PERSISTENT_CLASS_FIELDS
            && self.initialized_classes.len() <= crate::runtime::MAX_PERSISTENT_INITIALIZED_CLASSES
        {
            return Ok(());
        }
        let stored = self.host.store_persistent_class_state_shared(
            Arc::clone(&self.static_fields),
            Arc::clone(&self.initialized_classes),
        );
        if stored.is_err() {
            let (fields, inits) = self.host.persistent_class_state_shared();
            self.static_fields = fields;
            self.initialized_classes = inits;
            self.host.unknown_operand_call(&MethodRef {
                owner: "java/lang/Class".into(),
                name: "<persistent-statics>".into(),
                descriptor: "()V".into(),
            })?;
        }
        Ok(())
    }

    /// Persist virtual I/O tables in place (identical to `HostSession::store` + `open`),
    /// skipping work when all four CoW `Arc`s already match `host`.
    fn sync_io_state_in_place(&mut self, io_paths_swept: &mut bool) -> Result<(), NativeError> {
        let paths_same = self.io_paths.same_table(&self.host.io_paths);
        let files_same = self.io_files.same_table(&self.host.io_files);
        let bytes_same = self.io_file_bytes.same_table(&self.host.io_file_bytes);
        let dirs_same = self.io_dirs.same_table(&self.host.io_dirs);
        if paths_same && files_same && bytes_same && dirs_same {
            if !*io_paths_swept {
                self.io_sweep_text_readers();
                if !self.io_paths.same_table(&self.host.io_paths) {
                    self.host.io_paths = self.io_paths.clone();
                }
                *io_paths_swept = true;
            }
            return Ok(());
        }
        self.io_sweep_text_readers();
        let stored = self.host.store_persistent_io_state_shared(
            self.io_paths.clone(),
            self.io_files.clone(),
            self.io_file_bytes.clone(),
            self.io_dirs.clone(),
        );
        if stored.is_err() {
            let (paths, files, file_bytes, dirs) = self.host.persistent_io_state_shared();
            self.io_paths = paths;
            self.io_files = files;
            self.io_file_bytes = file_bytes;
            self.io_dirs = dirs;
            *io_paths_swept = false;
        } else {
            *io_paths_swept = true;
        }
        stored
    }

    /// Run the exact resident-heap GC threshold check in place, only moving the heap into
    /// `host.store_resident_heap` when collection is actually triggered or `host.heap` is
    /// unexpectedly non-empty.
    fn sync_resident_heap_in_place(
        &mut self,
        io_paths_swept: &mut bool,
    ) -> Result<(), NativeError> {
        let host_heap_empty = self.host.heap.fields.is_empty()
            && self.host.heap.arrays.is_empty()
            && self.host.heap.string_builders.is_empty()
            && self.host.heap.enum_constants.is_empty()
            && self.host.heap.next_object <= self.next_object
            && self.host.heap.next_array <= self.next_array
            && (self.host.heap.heap_flags & !self.heap_flags) == 0;
        self.next_object = self.next_object.max(self.host.allocation_floor.0);
        self.next_array = self.next_array.max(self.host.allocation_floor.1);
        self.host.allocation_floor.0 = self.host.allocation_floor.0.max(self.next_object);
        self.host.allocation_floor.1 = self.host.allocation_floor.1.max(self.next_array);
        let entries = crate::runtime::heap::runtime_heap_entries(
            self.fields.len(),
            self.arrays.len(),
            self.string_builders.len(),
            self.enum_constants.len(),
            self.host,
        );
        let needs_collect = !host_heap_empty
            || (!self.host.collections_paused
                && (entries
                    > self
                        .host
                        .heap
                        .live
                        .saturating_mul(2)
                        .saturating_add(crate::runtime::heap::COLLECT_SLACK)
                    || self.fields.len() > 2 * crate::runtime::heap::MAX_RESIDENT_FIELDS
                    || self.arrays.len() > 2 * crate::runtime::heap::MAX_RESIDENT_ARRAYS));
        if !needs_collect {
            return Ok(());
        }
        // Release runtime's `Arc` on `io_paths` so `collect()`'s `host.io_paths.retain` mutates
        // in place without cloning, then re-share it immediately after.
        self.io_paths = Default::default();
        let heap_result = self.persist_resident_heap();
        self.adopt_resident_heap();
        self.io_paths = self.host.io_paths.clone();
        *io_paths_swept = false;
        heap_result
    }

    /// Reset every ephemeral per-runtime field and per-runtime memo cache to its freshly-opened
    /// state. Exhaustively destructures `Runtime` so adding a new field is a compile error until
    /// classified here.
    fn reset_ephemeral_for_collection_point(&mut self) {
        let Self {
            // Borrowed / immutable:
            classes: _,
            host,
            callback_infos: _,
            invoke_hooks: _,
            anchor_hooks: _,
            modify_hooks: _,
            budget: _,
            unknown_value_markers: _,
            // Host-derived snapshots (refreshed in `HostSession::collection_point_in_place`):
            mixin_index,
            linked: _,
            // Persisted class state (synced in `sync_class_state_in_place`):
            static_fields: _,
            initialized_classes: _,
            // Persisted I/O state (synced in `sync_io_state_in_place`):
            io_paths: _,
            io_files: _,
            io_file_bytes: _,
            io_dirs: _,
            // Preserved `StreamTables` (15 fields, unchanged across `collection_point`):
            string_readers: _,
            reader_positions_unknown: _,
            io_stream_paths: _,
            io_stream_wraps: _,
            io_counted_streams: _,
            io_touched_streams: _,
            io_channel_streams: _,
            io_writers: _,
            io_closed: _,
            io_retired_readers: _,
            io_writer_bytes: _,
            io_stream_positions: _,
            io_writer_charsets: _,
            io_writer_sinks: _,
            counted_text_objects: _,
            // Persisted resident heap (synced in `sync_resident_heap_in_place`):
            fields: _,
            arrays: _,
            string_builders: _,
            enum_constants: _,
            next_object: _,
            next_array: _,
            heap_flags: _,
            // Ephemeral per-runtime state (21 fields, reset every `collection_point`):
            calls,
            instructions,
            streams,
            next_stream,
            pipelines,
            counted_strings,
            identity_collections,
            string_pool,
            gson_writers,
            string_builder_capacities,
            scanners,
            watch,
            annotations,
            next_annotation,
            pending_skipped_new,
            stream_plan,
            store_verdict,
            depth,
            next_frame_id,
            shape_extraction,
            check_shape_probes,
        } = self;

        *calls = 0;
        *instructions = 0;
        if !streams.is_empty() {
            streams.clear();
        }
        *next_stream = 0;
        if !pipelines.is_empty() {
            *pipelines = Default::default();
        }
        if !counted_strings.is_empty() {
            counted_strings.clear();
        }
        if !identity_collections.is_default() {
            *identity_collections = Default::default();
        }
        if !string_pool.is_empty() {
            *string_pool = Default::default();
        }
        if !gson_writers.is_empty() {
            gson_writers.clear();
        }
        if !string_builder_capacities.is_empty() {
            string_builder_capacities.clear();
        }
        if !scanners.is_empty() {
            scanners.clear();
        }
        if !watch.is_empty() {
            *watch = Default::default();
        }
        if !annotations.is_empty() {
            annotations.clear();
        }
        *next_annotation = 0;
        if !pending_skipped_new.is_empty() {
            *pending_skipped_new = Vec::new();
        }
        if !stream_plan.is_empty() {
            *stream_plan = Default::default();
        }
        if store_verdict.get_mut().is_some() {
            *store_verdict.get_mut() = None;
        }
        *depth = 0;
        *next_frame_id = 0;
        *shape_extraction = None;
        *check_shape_probes = false;

        // Always discard per-runtime memoized verdicts (`voxel_shape_gate.rs:948`, commit 275bc7731).
        mixin_index.shape_site = None;
        mixin_index.block_hooks.clear();
        mixin_index.shape_verdicts.clear();

        // Re-assert `unknown_value_markers` = `true` on `host`, matching drop + `persistent_runtime`.
        let _ = host.replace_unknown_value_markers(true);
    }

    /// Drop one object's rows: the ones keyed by its marker, and its in-memory sink.
    fn forget_stream_rows(&mut self, marker: &str) {
        // Fileio round 11: a read stream collected unclosed changed nothing in its file. It
        // held the file for rule 4 until now, and still does (`io_open_reader_key`), so no
        // answer depends on when Java collected it, and its file's contents stay known.
        // A writer that holds back no text is no different (`Runtime::io_idle_writer`).
        let reader = !self.io_stream_closed(marker)
            && (self.io_read_only_chain(marker) || self.io_idle_writer(marker));
        // Review round 5 (R4-H3): a writer collected before it was closed. JDK 25's encoder
        // writes its buffer out every 8192 bytes and drops the rest unflushed, so what reached
        // the file depends on buffer sizes the model does not follow: its file is unknown.
        if !reader
            && !self.io_stream_closed(marker)
            && (self.io_is_writer_marker(marker) || self.io_channel_streams.contains(marker))
            && let Some(path) = self
                .io_sink_key(marker)
                .and_then(|key| key.strip_prefix("file:").map(str::to_owned))
        {
            self.io_mark_file_unknown(&path);
        }
        // Review round 7 (B8): a stream collected before it was closed held its file open
        // until now, so every call naming the file was counted (rule 4). Its file stays
        // unknown, so the same calls are still counted: no answer depends on when Java
        // collected the stream.
        if !self.io_stream_closed(marker) {
            let open = self
                .io_stream_paths
                .get(marker)
                .or_else(|| {
                    self.io_paths
                        .get(marker)
                        .filter(|_| crate::runtime::jar_object::key_class(marker) != Some("java/io/File"))
                })
                .cloned();
            if let Some(path) = open {
                let path = host_path::sandbox_canonical(&path);
                if reader {
                    // A retired reader held nothing (`Runtime::io_reader_retired`).
                    if !self.io_chain_counted(marker) {
                        self.io_leave_reader_open(marker, path);
                    }
                } else {
                    self.io_mark_file_unknown(&path);
                }
            }
        }
        // Review round 6 (R5-H5): a wrapper collected open may have read ahead of what it gave
        // out (a `BufferedReader`'s buffer): what it wraps is no longer the model's to answer.
        // Fileio round 11: under a reader, only the wrapped streams' own calls are counted; the
        // file is unchanged.
        if !self.io_stream_closed(marker)
            && let Some(inner) = self.io_stream_wraps.get(marker).cloned()
        {
            if reader {
                let mut current = inner;
                for _ in 0..16 {
                    self.io_counted_streams.insert(current.clone());
                    match self.io_stream_wraps.get(&current) {
                        Some(next) => current = next.clone(),
                        None => break,
                    }
                }
            } else {
                self.io_poison_stream(&inner);
            }
        }
        // A collected stream is closed for good (Java never flushed what it buffered): its
        // file's sink rows go with the last open stream over that file, as at `close`.
        self.io_closed.insert(marker.to_owned());
        self.io_release_file_sink(marker);
        let sink = format!("mem:{marker}");
        self.string_readers.remove(marker);
        self.reader_positions_unknown.remove(marker);
        self.io_stream_paths.remove(marker);
        // Its link to what it wraps (a wrapped stream outlives its wrapper: the wrapper holds it).
        self.io_stream_wraps.remove(marker);
        self.io_counted_streams.remove(marker);
        self.io_touched_streams.remove(marker);
        self.io_channel_streams.remove(marker);
        self.io_closed.remove(marker);
        self.io_retired_readers.remove(marker);
        self.io_stream_positions.remove(marker);
        self.io_writer_sinks.remove(marker);
        self.counted_text_objects.remove(marker);
        for key in [marker, sink.as_str()] {
            self.io_writers.remove(key);
            self.io_writer_bytes.remove(key);
            self.io_writer_charsets.remove(key);
            self.counted_text_objects.remove(key);
        }
        self.io_paths.remove(marker);
        self.io_paths.remove(&Self::io_text_reader_key(marker));
    }
}

/// The open streams' tables of a finished session, for the session that replaces it
/// ([`HostSession::finish_keeping_streams`]).
pub struct SessionStreams(Option<StreamTables>);

/// H6 review round 2 (docs/hotspot/sandbox.md, "File streams"): whether HotSpot answers a
/// file-stream call from the model, or counts it. HotSpot answers only calls whose answer the
/// model is shown to give exactly; everything else is counted.
#[derive(Debug, PartialEq, Eq)]
pub enum StreamVerdict {
    /// Run the member in the session's runtime.
    Answer,
    /// Count the call. `writes` is the file the JDK call may have changed, which is unknown
    /// from now on; `file` is the file an output stream writes, which every later counted
    /// call on the same stream may change.
    Count {
        writes: Option<String>,
        file: Option<String>,
    },
}

/// w1220 P5: the file epoch's cause for registration effects accounted where no answered call
/// is at hand ([`HostContext::account_pending_registration_effects`]). Not a Java member: no
/// class of that name exists, so no counted call or allow-list entry can share it.
pub const PENDING_REGISTRATION_EFFECTS: (&str, &str, &str) =
    ("decaf/RegistrationEffects", "pending", "()V");

/// The UTF-8 charset marker `FileStreams` sends (`charset/<name>`).
const UTF8_MARKER: &str = "charset/UTF-8";

/// Text the stream model answers exactly: no supplementary character (the model's text is a
/// Rust string, which cannot hold one half of a pair) and no U+FFFD (what a lone surrogate
/// from Java becomes on the way in).
fn exact_text(text: &str) -> bool {
    text.chars().all(|c| c <= '\u{FFFF}' && c != '\u{FFFD}')
}

fn exact_bytes(bytes: &[u8]) -> bool {
    std::str::from_utf8(bytes).is_ok_and(exact_text)
}

fn int_operand(args: &[Value], index: usize) -> Option<i64> {
    match args.get(index)? {
        Value::Int(value) => Some(i64::from(*value)),
        Value::Long(value) => Some(*value),
        _ => None,
    }
}

impl HostContext<'_, '_> {
    /// The file `path` names in the model, canonical, when the model answers for that path
    /// (review round 3, `Runtime::io_path_answerable`: no NUL, no `..` or inner `.`, inside the
    /// modelled roots, no regular file above it). `None` counts the call.
    ///
    /// `constructor`: a stream constructor that names its file. Its leading `./` is read
    /// away (realpack-r13, `file_spelling_blind_member`): the stream is keyed by the
    /// canonical path, and a failed open is counted here, never thrown with the path's text.
    /// A text over PATH_MAX keeps its `./` and is counted (`strip_leading_dot_segments`).
    fn stream_path(&mut self, value: Option<&Value>, constructor: bool) -> Option<String> {
        let value = match value? {
            Value::Ref(None) => return None,
            value => value,
        };
        let raw = self.runtime.io_path_raw(value)?.to_owned();
        let raw = if constructor {
            crate::runtime::strip_leading_dot_segments(&raw)
        } else {
            raw.as_str()
        };
        if !self.runtime.io_path_answerable(raw) {
            return None;
        }
        self.runtime.io_path_of(value)
    }

    /// The canonical file a stream constructor or factory names, answerable or not: the file
    /// a counted stream's constructor leaves unknown (review round 3).
    pub fn stream_file(&self, value: Option<&Value>) -> Option<String> {
        match value? {
            Value::Ref(None) => None,
            value => self.runtime.io_path_of(value),
        }
    }

    /// Use the interpreter's read classification for cross-thread file ordering.
    pub fn read_only_file_call(&self, call: &MethodRef) -> bool {
        crate::runtime::io_epoch::read_only_file_member(&call.owner, &call.name)
    }

    /// Whether canonical `path`, or anything above it, is unknown (`Runtime::io_file_unknown`).
    pub fn file_unknown(&self, path: &str) -> bool {
        self.runtime.io_file_unknown(path)
    }

    /// Whether canonical `path` is a declared session file, or at or below a declared session
    /// folder, and still known: the only paths a worker's ordered write may change.
    pub fn session_path_known(&self, path: &str) -> bool {
        self.runtime.host.session_owned(path) && !self.runtime.io_file_unknown(path)
    }

    /// Whether the model holds something at canonical `path`. It opens no resource, unlike
    /// `Runtime::file_kind`, and says nothing about a path that is unknown.
    pub fn file_present(&self, path: &str) -> bool {
        let rt = &*self.runtime;
        file_attributes::known_directory(&rt.io_dirs, &rt.io_files, path)
            || rt.io_files.contains_key(path)
            || rt.io_file_bytes.contains_key(path)
            || rt.host.query_resource(path).is_some()
    }

    /// Whether `Files.newOutputStream` with these option markers is the create-or-truncate
    /// open [`Self::stream_verdict`] answers.
    pub fn truncating_options(&self, options: &[Value]) -> bool {
        options.is_empty() || crate::runtime::open_options::creates_or_truncates(options)
    }

    /// Whether a stream other than `except` is open over `path`: Java gives each its own
    /// position and buffer, which one shared model sink cannot follow.
    fn stream_open_on(&self, path: &str, except: Option<&str>) -> bool {
        let rt = &*self.runtime;
        // Fileio round 11: a reader left open still holds its file (`io_open_reader_key`).
        if rt.io_reader_left_open(path) {
            return true;
        }
        rt.io_paths
            .iter()
            .chain(rt.io_stream_paths.iter())
            .any(|(marker, open)| {
                open == path
                    && Some(marker.as_str()) != except
                    && !marker.starts_with('?')
                    && crate::runtime::jar_object::packaged_key_class(marker) != Some("java/io/File")
                    && !rt.io_closed.contains(marker)
                    && !rt.io_reader_retired(marker)
            })
    }

    /// The bytes the model holds for an existing regular file, if any.
    fn stream_file_bytes(&mut self, path: &str) -> Option<Vec<u8>> {
        if self.runtime.file_kind(path) != file_attributes::FileKind::RegularFile {
            return None;
        }
        let rt = &*self.runtime;
        rt.io_file_bytes
            .get(path)
            .cloned()
            .or_else(|| rt.io_files.get(path).map(|text| text.as_bytes().to_vec()))
    }

    /// Whether an open for reading `path` is answered: a known regular file, nothing else
    /// open over it, and, for text, bytes that are UTF-8 the model can hold exactly. A text
    /// open may join the text readers of a declared session config file
    /// (`Runtime::io_only_text_readers_open_on`).
    fn stream_read_open(&mut self, path: &str, text: bool) -> bool {
        if self.runtime.io_file_unknown(path)
            || (self.stream_open_on(path, None)
                && !(text && self.runtime.io_only_text_readers_open_on(path, None)))
        {
            return false;
        }
        match self.stream_file_bytes(path) {
            Some(bytes) => !text || exact_bytes(&bytes),
            None => false,
        }
    }

    /// Whether an open for writing `path` is answered (round 4, rule 3): writes are on
    /// ([`crate::runtime::IO_ANSWER_WRITES`]); an existing regular file or a new file in an existing
    /// directory (the strict path rule, checked at [`Self::stream_path`], makes every
    /// ancestor a known directory); nothing unknown at or above it; nothing else open over
    /// it; and, for an append, a known file whose bytes (for text) are UTF-8 the model can
    /// hold exactly.
    fn stream_write_open(&mut self, path: &str, append: bool, text: bool) -> bool {
        // Fileio round 11: a write-open over a file only readers hold is JDK 25's open with none
        // (`Runtime::io_only_readers_open_on`); the interpreter's file gate then retires the
        // readers as it runs the open (rule 4, `Runtime::io_retire_readers_on`).
        if !crate::runtime::IO_ANSWER_WRITES
            || (self.stream_open_on(path, None)
                && !self.runtime.io_only_readers_open_on(path, None))
            || self.runtime.io_file_unknown(path)
        {
            return false;
        }
        match self.runtime.file_kind(path) {
            file_attributes::FileKind::Directory => false,
            file_attributes::FileKind::RegularFile => {
                !append
                    || !text
                    || self
                        .stream_file_bytes(path)
                        .is_some_and(|bytes| exact_bytes(&bytes))
            }
            file_attributes::FileKind::Missing => path
                .rsplit_once('/')
                .map(|(parent, _)| if parent.is_empty() { "/" } else { parent })
                .is_some_and(|parent| {
                    self.runtime.file_kind(parent) == file_attributes::FileKind::Directory
                }),
        }
    }

    /// A valid `(array, off, len)` range over a runtime array operand.
    fn stream_range(&self, args: &[Value]) -> bool {
        let Some(length) = args
            .first()
            .and_then(|array| self.runtime.owned_array(array))
            .map(|array| array.len() as i64)
        else {
            return false;
        };
        match (int_operand(args, 1), int_operand(args, 2)) {
            (Some(off), Some(len)) => off >= 0 && len >= 0 && off + len <= length,
            _ => false,
        }
    }

    /// The `char` operands of a writer call carry no surrogate.
    fn stream_chars_exact(&self, args: &[Value], range: Option<(i64, i64)>) -> bool {
        let Some(chars) = args
            .first()
            .and_then(|array| self.runtime.owned_array(array))
        else {
            return false;
        };
        let (off, len) = range.unwrap_or((0, chars.len() as i64));
        chars
            .iter()
            .skip(off as usize)
            .take(len as usize)
            .all(|c| matches!(c, Value::Int(c) if !(0xd800..0xe000).contains(c)))
    }

    /// H6 review round 2: whether HotSpot answers this file-stream call or counts it. The
    /// allow-list: an open of a known existing file or a new file in an existing directory,
    /// plain or appending, with the default or UTF-8 charset; byte and UTF-8 text reads and
    /// writes with valid operands; `close`; `available`; `skip` with a valid count. Any call
    /// on a closed stream but `close`, on a stream over a file whose contents are unknown, or
    /// on a second stream over one file, is counted, as is every member not named here.
    pub fn stream_verdict(
        &mut self,
        constructor: bool,
        m: &MethodRef,
        receiver: Option<&str>,
        args: &[Value],
    ) -> StreamVerdict {
        let count = |writes: Option<String>| StreamVerdict::Count {
            file: writes.clone(),
            writes,
        };
        let owner = m.owner.as_str();
        let desc = m.descriptor.as_str();
        if constructor {
            let path = self.stream_path(args.first(), true);
            let charset_ok = |index: usize| matches!(args.get(index), Some(Value::Ref(Some(marker))) if marker == UTF8_MARKER);
            let flag = |index: usize| int_operand(args, index).is_some_and(|flag| flag != 0);
            let named =
                desc.starts_with("(Ljava/lang/String;") || desc.starts_with("(Ljava/io/File;");
            let Some(path) = path.filter(|_| named) else {
                return count(None);
            };
            let rest = &desc[desc.find(';').map_or(0, |at| at + 1)..];
            return match (owner, rest) {
                ("java/io/FileInputStream", ")V") => {
                    if self.stream_read_open(&path, false) {
                        StreamVerdict::Answer
                    } else {
                        count(None)
                    }
                }
                ("java/io/FileReader", ")V") => {
                    if self.stream_read_open(&path, true) {
                        StreamVerdict::Answer
                    } else {
                        count(None)
                    }
                }
                ("java/io/FileReader", "Ljava/nio/charset/Charset;)V") if charset_ok(1) => {
                    if self.stream_read_open(&path, true) {
                        StreamVerdict::Answer
                    } else {
                        count(None)
                    }
                }
                ("java/io/FileOutputStream", ")V" | "Z)V") => {
                    // Review round 3: an appending `FileOutputStream` is counted.
                    let append = rest == "Z)V" && flag(1);
                    if !append && self.stream_write_open(&path, false, false) {
                        StreamVerdict::Answer
                    } else {
                        count(Some(path))
                    }
                }
                ("java/io/FileWriter", ")V" | "Z)V") => {
                    let append = rest == "Z)V" && flag(1);
                    if self.stream_write_open(&path, append, true) {
                        StreamVerdict::Answer
                    } else {
                        count(Some(path))
                    }
                }
                (
                    "java/io/FileWriter",
                    "Ljava/nio/charset/Charset;)V" | "Ljava/nio/charset/Charset;Z)V",
                ) if charset_ok(1) => {
                    let append = rest.ends_with("Z)V") && flag(2);
                    if self.stream_write_open(&path, append, true) {
                        StreamVerdict::Answer
                    } else {
                        count(Some(path))
                    }
                }
                ("java/io/FileOutputStream" | "java/io/FileWriter", _) => count(Some(path)),
                _ => count(None),
            };
        }
        let Some(marker) = receiver else {
            // `Files.newInputStream`: no options or CREATE alone. `newOutputStream`:
            // no options, or a set the model's create-or-truncate open answers exactly
            // (`CREATE` and `TRUNCATE_EXISTING`, with any of `WRITE`, `SYNC`, `DSYNC`,
            // `SPARSE`: Sound Physics' configs). Anything else is counted.
            let path = match self.runtime.io_session_dot_path(m, args) {
                // Plain text that rule 2 accepts is already canonical.
                Some(plain) => self.runtime.io_path_answerable(&plain).then_some(plain),
                None => self.stream_path(args.first(), false),
            };
            let default_open = args
                .get(1)
                .is_some_and(|options| self.runtime.io_empty_array(options));
            let truncating_open = default_open
                || args
                    .get(1)
                    .and_then(|options| self.runtime.owned_array(options))
                    .is_some_and(|options| crate::runtime::open_options::creates_or_truncates(&options));
            return match (owner, m.name.as_str(), path) {
                ("java/nio/file/Files", "newInputStream", Some(path)) => {
                    let create_input = self.runtime.io_create_input(m, args);
                    // CREATE on a read never creates. Let the interpreter throw
                    // NoSuchFileException with the caller's original path.
                    let missing = create_input
                        && !self.runtime.io_file_unknown(&path)
                        && !self.stream_open_on(&path, None)
                        && self.runtime.file_kind(&path) == file_attributes::FileKind::Missing;
                    if missing
                        || ((default_open || create_input) && self.stream_read_open(&path, false))
                    {
                        StreamVerdict::Answer
                    } else {
                        count(None)
                    }
                }
                ("java/nio/file/Files", "newOutputStream", Some(path)) => {
                    if truncating_open && self.stream_write_open(&path, false, false) {
                        StreamVerdict::Answer
                    } else {
                        count(Some(path))
                    }
                }
                _ => count(None),
            };
        };
        let rt = &*self.runtime;
        let path = rt
            .io_paths
            .get(marker)
            .or_else(|| rt.io_stream_paths.get(marker))
            .cloned();
        let output = matches!(
            owner,
            "java/io/FileOutputStream" | "java/io/OutputStream" | "java/io/FileWriter"
        );
        let mutates = output
            && (m.name.starts_with("write")
                || m.name.starts_with("append")
                || m.name == "flush"
                || m.name == "close");
        let counted = || StreamVerdict::Count {
            writes: path.clone().filter(|_| mutates),
            file: path.clone().filter(|_| output),
        };
        let Some(file) = path.as_deref() else {
            return counted();
        };
        // `close` answers `void` whatever the file holds (Java's encoders replace what they
        // cannot write), and a second `close` does nothing: the model marks the stream
        // closed and keeps an unknown file unknown (`io_unknown_file_gate`).
        if m.name == "close" && desc == "()V" {
            return StreamVerdict::Answer;
        }
        // Fileio round 11: a reader a write-open retired (`Runtime::io_retire_readers_on`) is
        // counted from then on, as the interpreter counts it (file gate, step 0).
        if rt.io_file_unknown(file) || rt.io_closed.contains(marker) || rt.io_chain_counted(marker)
        {
            return counted();
        }
        let answer = match (owner, m.name.as_str(), desc) {
            (
                "java/io/FileOutputStream" | "java/io/OutputStream" | "java/io/FileWriter",
                "flush",
                "()V",
            ) => true,
            ("java/io/FileOutputStream", "write", "(I)V") => true,
            ("java/io/FileOutputStream", "write", "([B)V") => args
                .first()
                .is_some_and(|array| rt.owned_array(array).is_some()),
            ("java/io/FileOutputStream" | "java/io/OutputStream", "write", "([BII)V") => {
                self.stream_range(args)
            }
            ("java/io/FileInputStream" | "java/io/InputStream", "read", "()I")
            | ("java/io/FileInputStream" | "java/io/InputStream", "readAllBytes", "()[B")
            | ("java/io/FileInputStream" | "java/io/InputStream", "available", "()I") => true,
            // Files.newInputStream's channel reads at most the remaining bytes.
            // The runtime bounds the slice before allocating the result.
            ("java/io/InputStream", "readNBytes", "(I)[B") => {
                rt.io_channel_streams.contains(marker)
                    && int_operand(args, 0).is_some_and(|len| len >= 0)
            }
            ("java/io/FileInputStream" | "java/io/InputStream", "read", "([B)I") => args
                .first()
                .is_some_and(|array| rt.owned_array(array).is_some()),
            ("java/io/FileInputStream" | "java/io/InputStream", "read", "([BII)I") => {
                self.stream_range(args)
            }
            ("java/io/FileInputStream" | "java/io/InputStream", "skip", "(J)J") => {
                let size = rt.io_file_bytes.get(file).map_or(0, Vec::len) as i64;
                let position = rt.io_stream_positions.get(marker).copied().unwrap_or(0) as i64;
                int_operand(args, 0).is_some_and(|n| n >= 0 && n <= size - position)
            }
            ("java/io/FileWriter", "write", "(I)V") => {
                int_operand(args, 0).is_some_and(|c| !(0xd800..0xe000).contains(&(c & 0xffff)))
            }
            ("java/io/FileWriter", "write", "(Ljava/lang/String;)V") => {
                matches!(args.first(), Some(Value::Ref(Some(text))) if exact_text(text))
            }
            ("java/io/FileWriter", "write", "(Ljava/lang/String;II)V") => match args.first() {
                Some(Value::Ref(Some(text))) if exact_text(text) => {
                    let units = text.encode_utf16().count() as i64;
                    matches!(
                        (int_operand(args, 1), int_operand(args, 2)),
                        (Some(off), Some(len)) if off >= 0 && len >= 0 && off + len <= units
                    )
                }
                _ => false,
            },
            ("java/io/FileWriter", "write", "([C)V") => self.stream_chars_exact(args, None),
            ("java/io/FileWriter", "write", "([CII)V") => {
                self.stream_range(args)
                    && self.stream_chars_exact(args, int_operand(args, 1).zip(int_operand(args, 2)))
            }
            ("java/io/FileReader", "read", "()I") | ("java/io/FileReader", "ready", "()Z") => true,
            // Review round 3: `FileStreams.TextInput`'s bulk read asks first
            // (`Access::Verdict`), then reads through `read()`: an open, known reader and a
            // valid range only.
            ("java/io/FileReader", "read", "([CII)I") => self.stream_range(args),
            ("java/io/FileReader", "skip", "(J)J") => int_operand(args, 0).is_some_and(|n| n >= 0),
            _ => false,
        };
        if answer {
            StreamVerdict::Answer
        } else {
            counted()
        }
    }

    /// Count a stream call [`Self::stream_verdict`] did not answer: the file it may have
    /// changed is unknown from now on, and the call answers its placeholder.
    pub fn count_stream_call(
        &mut self,
        m: &MethodRef,
        writes: Option<&str>,
    ) -> Result<Value, NativeError> {
        if let Some(path) = writes {
            self.runtime.io_mark_file_unknown(path);
        }
        self.runtime.host.unknown_operand_call(m)
    }

    /// Mark `path` unknown: a call HotSpot counted on the Java side may have written it.
    pub fn mark_file_unknown(&mut self, path: &str) {
        let path = host_path::sandbox_canonical(path);
        self.runtime.io_mark_file_unknown(&path);
    }

    /// Review round 3: mark `path` itself unknown (`Runtime::io_mark_path_unknown`): a call
    /// HotSpot counted named it, so what is there, and below it, is unknown. `/` marks every
    /// path: the epoch (a counted reflective call that reached a stand-in stream,
    /// `FileStreams.poison`).
    pub fn mark_path_unknown(&mut self, path: &str) {
        let path = host_path::sandbox_canonical(path);
        if path == "/" {
            self.taint_session_files(&[]);
        }
        self.runtime.io_mark_path_unknown(&path);
    }

    /// A failed mutation, a worker conflict or a poisoned stream may have
    /// changed a session file. Local marks must still stop its later reads.
    /// No paths means the effect cannot be confined.
    pub fn taint_session_files(&mut self, paths: &[String]) {
        self.runtime.io_taint_session_files(paths);
    }

    /// Called only when a file effect was counted, never a successful write.
    pub fn session_mutation(&self, call: &MethodRef) -> bool {
        self.runtime.io_session_mutation(call)
    }

    /// The paths are plain JDK file names taken from the original arguments.
    pub fn counted_file_paths(&mut self, call: &MethodRef, paths: &[String]) {
        if self.session_mutation(call) {
            // An open channel outlives its open, so its path must be the file's one spelling in
            // the game folder. `..` below an unknown directory, or a path like
            // `/proc/self/cwd/config/x`, may reach a declared file under another name.
            if (call.owner.as_str(), call.name.as_str())
                == ("java/nio/channels/FileChannel", "open")
                && !paths.iter().all(|path| {
                    crate::runtime::host_path::strictly_spelled(path)
                        && crate::runtime::file_attributes::within_modelled_roots(
                            &crate::runtime::host_path::sandbox_canonical(path),
                        )
                })
            {
                self.runtime.io_taint_session_files(&[]);
                return;
            }
            let canonical: Vec<_> = paths
                .iter()
                .map(|p| crate::runtime::host_path::sandbox_canonical(p))
                .collect();
            // The bridge names the directory only for an empty attribute array.
            if let ("java/nio/file/Files", "createTempFile", [directory]) =
                (call.owner.as_str(), call.name.as_str(), &canonical[..])
            {
                self.runtime.io_taint_created_in(directory);
            } else {
                self.runtime.io_taint_counted_paths(call, &canonical);
            }
        }
    }

    /// Current virtual bytes for the launcher's declared session files. No
    /// byte slice for a missing, open, poisoned or otherwise unknown file.
    /// Reporting only, with no model accesses or new observations by a mod.
    pub fn session_config_snapshot(&self) -> impl Iterator<Item = (&str, Option<&[u8]>)> {
        let rt = &*self.runtime;
        rt.host.session_config_files.iter().map(|path| {
            let content = if rt.io_file_unknown(path) || self.stream_open_on(path, None) {
                None
            } else {
                rt.io_file_bytes
                    .get(path)
                    .map(Vec::as_slice)
                    .or_else(|| rt.io_files.get(path).map(String::as_bytes))
            };
            (path.as_str(), content)
        })
    }

    /// What the model holds for each session folder: `None` when it or a path below it is
    /// unknown, `Some(None)` when nothing is there, else the number of names in it. Reporting
    /// only, as [`Self::session_config_snapshot`].
    pub fn session_folder_snapshot(&self) -> impl Iterator<Item = (&str, Option<Option<usize>>)> {
        let rt = &*self.runtime;
        rt.host.session_folders.iter().map(|path| {
            let state = if rt.io_file_unknown(path) || rt.io_unknown_below(path) {
                None
            } else {
                match file_attributes::directory_listing(&rt.io_dirs, &rt.io_files, path) {
                    file_attributes::Listing::NotDirectory if rt.io_files.contains_key(path) => {
                        None // a file took the name
                    }
                    file_attributes::Listing::NotDirectory => Some(None),
                    file_attributes::Listing::Entries(names) => Some(Some(names.len())),
                    file_attributes::Listing::Unknown => None,
                }
            };
            (path.as_str(), state)
        })
    }

    /// Read the live root mark and the counted call behind it, if any. A path can
    /// be marked directly, so the mark alone determines whether the root is unknown.
    pub fn file_epoch(&self) -> (bool, Option<&(MethodRef, OperandTier)>) {
        let unknown = self.runtime.io_file_unknown("/");
        let cause = self.runtime.host.io_epoch_cause.as_deref();
        (unknown, cause.filter(|_| unknown))
    }

    /// Every file the model has below `folder`, with its bytes, or `None` where they are unknown.
    /// For a report.
    pub fn files_below(&mut self, folder: &str) -> BTreeMap<String, Option<Vec<u8>>> {
        let rt = &*self.runtime;
        let paths: BTreeSet<String> = (rt.io_files.keys().chain(rt.io_file_bytes.keys()))
            .filter(|path| {
                path.strip_prefix(folder)
                    .is_some_and(|rest| rest.starts_with('/'))
            })
            .cloned()
            .collect();
        paths
            .into_iter()
            .filter_map(|path| {
                if self.runtime.io_file_unknown(&path) {
                    return Some((path, None));
                }
                // A folder has a row of its own.
                let bytes = self.stream_file_bytes(&path)?;
                Some((path, Some(bytes)))
            })
            .collect()
    }

    /// Test support (decaf-hotspot's probe tables run many independent probes in one
    /// session): drop every unknown mark, the epoch included, so one probe's counted call
    /// does not decide the next probe's answers. The bridge never calls it.
    #[doc(hidden)]
    #[cfg(any(test, feature = "test-hooks"))]
    pub fn reset_file_marks_for_test(&mut self) {
        self.runtime.host.io_epoch_cause = None;
        self.runtime
            .io_paths
            .retain(|key, _| !key.starts_with("?unknown-") && !key.starts_with("?open-reader:"));
    }

    /// Review round 5 (`io_epoch.rs`): HotSpot counted `call`, whose receiver and operands
    /// Java classified as `tier` (`Boundary.operandTier`). Every counted call sets the epoch
    /// (the whole modelled file system unknown from now on) unless its member is on the
    /// file-inert allow-list at that tier.
    pub fn note_counted_call(&mut self, call: &MethodRef, tier: crate::runtime::OperandTier) {
        if crate::runtime::io_epoch::counted_call_sets_epoch(call, tier) {
            self.runtime.io_set_epoch(call, tier);
        }
    }

    /// w1220 P5: after `call` was answered outside the interpreter (the host door, a
    /// registration the embedder answered itself), set the epoch with `call` as its cause if
    /// a registration recorded since the last answer has Fabric listener effects nobody proved
    /// file-inert (`fabric_registry.rs`, "Registration effects"). The interpreter asks the
    /// same after each of its own dispatches. Nothing is counted.
    pub fn account_registration_effects(&mut self, call: &MethodRef) {
        self.runtime.account_registration_effects(call);
    }

    /// w1220 P5 review (P1-3, P2-1): settle what the selected game-target Mixins hook, from the
    /// embedder's Mixin-changed member set (`None` when unknown) and the runtime's own
    /// selection (`game_mixin_hooks.rs`). Until this is called every game member is hooked.
    pub fn settle_game_mixin_hooks(&mut self, changes: Option<Vec<String>>) {
        crate::runtime::game_mixin_hooks::settle(self.runtime, changes);
    }

    /// w1220 P5 review (P1-1): once the embedder's Mixin selection is done, set the file epoch
    /// the bootstrap pass set and `StdHost::defer_file_epoch_past_selection` held, with its
    /// cause; real Fabric runs that code after selection (`game_mixin_hooks.rs`).
    pub fn apply_deferred_file_epoch(&mut self) {
        self.runtime.apply_deferred_file_epoch();
    }

    /// w1220 P5 review (P2-1): the embedder answered `r` itself; set the file epoch, with `r` as
    /// its cause, when a selected game-target Mixin may hook it (`game_mixin_hooks.rs`).
    pub fn note_game_mixin_hooked_answer(&mut self, r: &MethodRef) {
        self.runtime.note_game_mixin_hooked_answer(r);
    }

    /// w1220 P5: [`Self::account_registration_effects`] where no answered call is at hand, for
    /// a registration recorded on a path no dispatch accounted (an embedder's own answer).
    /// The embedder calls this before it lets anything observe the session's files; the cause
    /// is [`PENDING_REGISTRATION_EFFECTS`].
    pub fn account_pending_registration_effects(&mut self) {
        if self.runtime.host.unproven_registration_effects() {
            self.runtime.io_set_epoch_from(
                &MethodRef {
                    owner: PENDING_REGISTRATION_EFFECTS.0.into(),
                    name: PENDING_REGISTRATION_EFFECTS.1.into(),
                    descriptor: PENDING_REGISTRATION_EFFECTS.2.into(),
                },
                crate::runtime::OperandTier::Other,
                crate::runtime::io_epoch::ladder::Source::Registration,
            );
        }
    }

    /// [`Self::note_counted_call`] for a call whose receiver and operands are already the
    /// interpreter's values (a stream member through the `io` native): the interpreter's own
    /// classification gives the tier, as it would for its own counted call.
    pub fn note_counted_values(
        &mut self,
        call: &MethodRef,
        receiver: Option<&Value>,
        args: &[Value],
    ) {
        let tier = self.runtime.io_call_tier(call, receiver, args);
        self.note_counted_call(call, tier);
    }

    /// Review round 3: a stream whose constructor was counted: every call on it is counted.
    /// Review round 7 (B8): it no longer registers its file as open. That row lasted until
    /// Java collected the stand-in, so whether a later call on the file was counted depended
    /// on GC timing. The caller marks the file unknown when it counts the constructor, which
    /// counts every later call naming the file, collected or not.
    pub fn register_counted_stream(&mut self, stream: &Value) {
        if let Value::Host(handle) = stream {
            self.runtime
                .io_counted_streams
                .insert(handle.key().to_owned());
        }
    }

    /// The file the stream with table key `key` has open, if the session knows one.
    pub fn stream_file_of(&self, key: &str) -> Option<String> {
        let rt = &*self.runtime;
        rt.io_paths
            .get(key)
            .or_else(|| rt.io_stream_paths.get(key))
            .cloned()
    }

    /// Review round 3: a counted stream's `close` closed it in Java.
    pub fn mark_stream_closed(&mut self, key: &str) {
        self.runtime.io_closed.insert(key.to_owned());
    }

    /// JDK 25 Files.copy(InputStream, Path) with no options. Only the private
    /// ResourceStream can supply this payload. None leaves its Java cursor and
    /// the session untouched so Models can count the original call.
    pub fn copy_resource_if_missing(
        &mut self,
        target: &str,
        encoded: &str,
    ) -> Result<Option<Value>, NativeError> {
        use base64_codec::{DecoderKind, decode};
        if !crate::runtime::IO_ANSWER_WRITES
            || target.len() > 4095
            || self.runtime.io_file_unknown("/")
            || self.runtime.has_class("java/nio/file/Files")
            || self.runtime.linked.contains_key("java/nio/file/Files")
        {
            return Ok(None);
        }
        let path = host_path::sandbox_canonical(target);
        let Some((parent, _)) = path.rsplit_once('/') else {
            return Ok(None);
        };
        // Establish the parent before io_path_answerable: a file_kind probe
        // of a missing ancestor can open a resource and drain its stream.
        let rt = &*self.runtime;
        let directory = |p| file_attributes::known_directory(&rt.io_dirs, &rt.io_files, p);
        if !directory(parent)
            || directory(&path)
            || rt.io_files.contains_key(&path)
            || rt.io_file_bytes.contains_key(&path)
            || rt.host.query_resource(&path).is_some()
            || rt.io_file_unknown(&path)
            || rt.io_unknown_below(&path)
            || self.stream_open_on(&path, None)
            || rt.io_stream_open_on(&path, None)
            || !self.runtime.io_path_answerable(target)
        {
            return Ok(None);
        }
        let bytes =
            decode(DecoderKind::Basic, encoded.as_bytes()).map_err(NativeError::Metadata)?;
        let size = bytes.len() + Runtime::<StdHost>::io_utf8_lossy(&bytes).len();
        if self.runtime.ensure_io_capacity(&path, size).is_err() {
            return Ok(None);
        }
        self.runtime.store_stream_copy(path, bytes).map(Some)
    }

    /// The path for ordering a missing-file stat against worker creations. Use the path's
    /// literal text even if it happens to spell an interpreter handle. A file that is
    /// present now may have been created by an unordered worker.
    pub fn attribute_path(&self, raw: &str) -> Option<String> {
        if !host_path::strictly_spelled(raw)
            || self.runtime.has_class("java/nio/file/Files")
            || self.runtime.linked.contains_key("java/nio/file/Files")
        {
            return None;
        }
        let path = host_path::sandbox_canonical(raw);
        (!path.starts_with(crate::runtime::library_dispatch::MOD_ROOT_PREFIX)).then_some(path)
    }

    /// Whether the game file `raw` (a path's text as Java holds it) is known to be missing with
    /// a known directory as its nearest existing ancestor, so a stat of it fails with `ENOENT`.
    /// This uses the same unknown-path check as a file open. A session folder declared
    /// absent at launch is independent of the global comparison mark. Its own marks
    /// and marks on parent directories still apply.
    pub fn file_known_absent(&mut self, raw: &str) -> bool {
        let Some(path) = self.attribute_path(raw) else {
            return false;
        };
        let rt = &*self.runtime;
        let directory = |p: &str| file_attributes::known_directory(&rt.io_dirs, &rt.io_files, p);
        let file = |p: &str| {
            rt.io_files.contains_key(p)
                || rt.io_file_bytes.contains_key(p)
                || rt.host.query_resource(p).is_some()
        };
        if (rt.io_file_unknown("/") && rt.host.session_folder_of(&path).is_none())
            || directory(&path)
            || file(&path)
            || rt.io_file_unknown(&path)
            || rt.io_unknown_below(&path)
            || self.stream_open_on(&path, None)
            || rt.io_stream_open_on(&path, None)
        {
            return false;
        }
        // Settle the ancestors before the path rule walks them: its `file_kind` probe of a
        // resource would open it and drain its stream.
        let mut at = path.as_str();
        loop {
            let Some((parent, _)) = at.rsplit_once('/') else {
                return false;
            };
            if directory(parent) {
                break;
            }
            if file(parent) {
                return false;
            }
            at = parent;
        }
        self.runtime.io_path_answerable_below_missing(raw)
    }

    /// Whether the session can move a closed, regular UTF-8 file onto a sibling with
    /// `ATOMIC_MOVE`. The caller still runs the real model instruction under the same lock.
    /// Neither a missing source (the exception carries two path fields) nor a resource
    /// alias (the old path could reappear on the next read) is handled here.
    pub fn can_move_atomic_sibling(&mut self, source: &str, target: &str) -> bool {
        use file_attributes::FileKind;
        if !crate::runtime::IO_ANSWER_WRITES
            || self.runtime.io_file_unknown("/")
            || self.runtime.has_class("java/nio/file/Files")
            || self.runtime.linked.contains_key("java/nio/file/Files")
        {
            return false;
        }
        // Limit work before normalizing the two names. Prove that all their parents
        // are model directories before io_path_answerable walks them. An ancestor
        // absent from the model could otherwise open and consume a jar resource.
        if source.len() > 4095 || target.len() > 4095 {
            return false;
        }
        let from = host_path::sandbox_canonical(source);
        let to = host_path::sandbox_canonical(target);
        if from == to
            || from.rsplit_once('/').map(|p| p.0) != to.rsplit_once('/').map(|p| p.0)
            || !self.runtime.io_files.contains_key(&from)
            || !self.runtime.io_path_answerable(source)
            || !self.runtime.io_path_answerable(target)
        {
            return false;
        }
        let (source, target) = (from, to);
        for path in [&source, &target] {
            if self.runtime.io_file_unknown(path)
                || self.runtime.io_unknown_below(path)
                || self.stream_open_on(path, None)
                || self.runtime.io_stream_open_on(path, None)
                || self.runtime.host.query_resource(path).is_some()
            {
                return false;
            }
        }
        let rt = &mut *self.runtime;
        if rt.file_kind(&source) != FileKind::RegularFile
            || rt.file_kind(&target) == FileKind::Directory
            || rt.ensure_io_capacity(&source, 0).is_err()
        {
            return false;
        }
        // invoke_files_move removes the source before rebuilding the target's UTF-8 view.
        // If the two source views agree, that store cannot add an entry or grow the byte
        // budget relative to the current state, including when replacing another file.
        matches!(
            (rt.io_files.get(&source), rt.io_file_bytes.get(&source)),
            (Some(text), Some(bytes)) if bytes.as_slice() == text.as_bytes()
        )
    }

    /// Review round 3: whether any stream the session holds is open over `path` (a
    /// whole-file read or stat under one is counted: the JDK's encoder flushes on its own).
    pub fn stream_open_on_path(&self, path: &str) -> bool {
        let path = host_path::sandbox_canonical(path);
        self.stream_open_on(&path, None)
    }

    /// Whether only text readers of its present bytes hold the declared session config file at
    /// `path` (`Runtime::io_only_text_readers_open_on`): `Files.exists` then answers.
    pub fn only_text_readers_open_on_path(&self, path: &str) -> bool {
        let path = host_path::sandbox_canonical(path);
        self.runtime.io_only_text_readers_open_on(&path, None)
    }

    /// A call off the dispatch thread named the file at `path` or used a stream on it: the
    /// readers now over it no longer share it (`Runtime::io_withdraw_text_readers`).
    pub fn withdraw_text_readers(&mut self, path: &str) {
        let path = host_path::sandbox_canonical(path);
        self.runtime.io_withdraw_text_readers(&path);
    }

    /// Fileio round 11b (ferrite-core's config save over the input stream it never closed):
    /// whether a whole-file write (`Files.write`, `Files.writeString`) at `path` goes ahead
    /// under rule 4 because only readers hold the file (`Runtime::io_only_readers_open_on`),
    /// as a write-open does ([`Self::stream_write_open`]). A whole-file write is an open, a
    /// write and a close; on Linux a read descriptor changes nothing it does to the file.
    ///
    /// H6 review round 2, for every other whole-file change
    /// ([`Self::whole_file_change_under_stream`]): Java's stream keeps its own position (and,
    /// for a reader, reads what the change left), where the model's stream holds its own copy
    /// and a writer's sink would put that copy back at `close`. The file is unknown from then
    /// on, and the caller counts the change. The sandbox runs whole-file models in a runtime
    /// of their own ([`HostSession::with_host_io`]), which sees the streams' paths but not
    /// their sinks, so this check is the session's.
    ///
    /// An idle writer (`Runtime::io_idle_writer`) holds the file like a reader. It retires here,
    /// before the write replaces what its sink is compared with.
    pub fn whole_file_write_over_readers(&mut self, path: &str) -> bool {
        let path = host_path::sandbox_canonical(path);
        let ahead =
            self.stream_open_on(&path, None) && self.runtime.io_only_readers_open_on(&path, None);
        if ahead {
            self.runtime.io_retire_idle_writers(&path, None);
        }
        ahead
    }

    /// Fileio round 11b: the whole-file write [`Self::whole_file_write_over_readers`] let go
    /// ahead went through (stored or counted): the readers over `path` retire, as the
    /// interpreter's `open_options::invoke_files` retires its own
    /// (`Runtime::io_retire_readers_after_whole_write`). What they would read next is the new
    /// file.
    pub fn retire_readers_after_whole_write(&mut self, path: &str) {
        let path = host_path::sandbox_canonical(path);
        self.runtime.io_retire_readers_after_whole_write(&path);
    }

    /// H6 review round 2: whether a whole-file `Files`/`File` change at `path` lands under a
    /// stream this session holds open (see the comment above [`Self::whole_file_write_over_readers`]).
    pub fn whole_file_change_under_stream(&mut self, path: &str) -> bool {
        let path = host_path::sandbox_canonical(path);
        if !self.stream_open_on(&path, None) {
            return false;
        }
        self.runtime.io_mark_file_unknown(&path);
        true
    }
}

/// A live model session. Its runtime owns the fields, arrays, class state and
/// allocation counters for every call in the scope of [`with_host_context`].
pub struct HostContext<'call, 'host> {
    runtime: &'call mut Runtime<'host, StdHost>,
    routes: &'call Routes,
    /// The session's poison mark ([`HostSession::poisoned`]); `None` for a context that
    /// [`with_host_context`] opened, whose runtime ends with it.
    poisoned: Option<&'call mut Option<String>>,
}

/// Cache key of `Runtime::mixin_index` from the last `open()` / refresh, so an in-place
/// `HostSession::collection_point()` only calls `RuntimeMixinState::from_jar` when one of its
/// inputs changed. `None` when `Host::class_precedence_key()` is `None` (uncacheable).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct MixinStateKey {
    side: MixinSide,
    linked_id: u64,
    precedence: crate::runtime::class_precedence::HostClassPrecedence,
    plugins: bool,
    launch_generation: u64,
    launch_ptr: usize,
}

impl MixinStateKey {
    fn of(host: &StdHost) -> Option<Self> {
        let precedence = host.class_precedence_key()?;
        let linked_id = host.linked_class_table().map_or(0, |t| t.cache_id());
        let launch_ptr = host
            .launch_mixin_decisions()
            .map_or(0, |arc| Arc::as_ptr(arc) as usize);
        Some(Self {
            side: host.mixin_side(),
            linked_id,
            precedence,
            plugins: crate::runtime::mixin_plugins::running_config_plugins(),
            launch_generation: interface_mixins::launch_generation(host),
            launch_ptr,
        })
    }
}

/// Default cadence for the debug-build full-rebuild parity check in
/// [`HostSession::collection_point`].
#[cfg(debug_assertions)]
const DEFAULT_COLLECTION_POINT_VERIFY_EVERY: u64 = 64;

/// A movable, exclusively accessed session for a native bridge. Keep it under
/// the bridge lock and borrow a context for each JNI entry. The heap stays
/// loaded until the next tick boundary or explicit finish.
pub struct HostSession {
    // Drop order matters: destroy the borrower before releasing its backing.
    runtime: Option<Box<Runtime<'static, StdHost>>>,
    backing: BackingAllocation,
    routes: Arc<Routes>,
    /// Set when a panic unwound out of a model call ([`HostContext::guarded`]), with the
    /// panic's message. The unwind skipped the interpreter's own bookkeeping (a failed class
    /// initialiser's rollback, the call depth, the stack walk), so the runtime's state is
    /// whatever it left: every later call refuses (an error the embedder counts) instead of
    /// answering from it, and the session does not store it ([`Self::finish`]). A refused
    /// disk-backed jar read (lazyjars, `jar_bytes`) is such a panic.
    poisoned: Option<String>,
    /// The stream tables between a store and the next open (H6).
    streams: Option<StreamTables>,
    /// Cache key of `runtime.mixin_index` from the last `open()` or in-place refresh.
    mixin_state_key: Option<MixinStateKey>,
    /// Whether `io_sweep_text_readers()` has already run on the currently shared `io_paths`.
    io_paths_swept: bool,
    /// Number of `collection_point()` calls completed on this session (debug parity cadence).
    #[cfg(debug_assertions)]
    collection_point_count: u64,
    /// Run a full `store()` + `open()` comparison every N-th `collection_point()` in debug
    /// builds (`0` disables, `1` checks every tick).
    #[cfg(debug_assertions)]
    verify_every: u64,
}

struct Backing {
    jar: NativeJar,
    host: StdHost,
    callbacks: CallbackInfos,
}

// Runtime is also used on the interpreter stack, where it borrows all three
// objects. Keep its owner at a stable address here. No live Box points at the
// allocation while the runtime has exclusive references into it.
struct BackingAllocation(std::ptr::NonNull<Backing>);

// SAFETY: the allocation has one owner. The Runtime and all backing data must
// independently be Send. The API only lends a context under an exclusive borrow.
unsafe impl Send for BackingAllocation where Backing: Send {}

impl Drop for BackingAllocation {
    fn drop(&mut self) {
        // SAFETY: created by Box::leak, freed exactly once, after runtime drops.
        unsafe { drop(Box::from_raw(self.0.as_ptr())) }
    }
}

/// One Mixin real Mixin selected for a class ([`ClassMixinSelection`], [`MixinSelection`]).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct SelectedMixin {
    /// The mixin class, as an internal name.
    pub name: String,
    /// Whether real Mixin selects it on that target for sure. False when the decision of the
    /// config plugin that controls it is not known, or when the launch selection as a whole is
    /// uncertain: real Fabric may apply it or leave it out.
    pub certain: bool,
}

/// M1 (docs/hotspot/mixin.md, "Asking which mixins a class has"): the launch's real Mixin
/// selection for one target class ([`HostContext::mixin_selection`], [`MixinSelection::for_class`]).
///
/// Answers alone without asking the JVM, even when `mixins` is empty.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClassMixinSelection {
    /// Mixins real Mixin selected (or may select) for this class, sorted by internal name.
    pub mixins: Vec<SelectedMixin>,
    /// Whether `mixins` is the exact set real Fabric selects for this class.
    ///
    /// `false` when `complete` is `false` (global uncertainty or target-level uncertainty without
    /// full mixin rows) or when any entry in `mixins` has `certain == false`.
    pub certain: bool,
    /// Whether `mixins` is a complete upper bound (superset) of every Mixin real Fabric may weave
    /// into this class.
    ///
    /// `false` when the launch is globally uncertain (`all_uncertain`) or this class is in
    /// `uncertain_targets` (an uncertain target with no full mixin rows). `true` when every Mixin
    /// real Fabric may weave into this class is present in `mixins` (even if some entries have
    /// `certain == false`).
    pub complete: bool,
}

/// M1 (docs/hotspot/mixin.md, "Asking which mixins a class has"): the launch's whole Mixin
/// selection ([`HostContext::launch_mixin_selection`]), serving both whole-launch consumers
/// (P1b/P3 `mixin::game::install`) and per-class queries ([`Self::for_class`]) from one unified
/// type without asking the JVM.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MixinSelection {
    /// Target class (internal name) → selected Mixins on that target, sorted by internal name.
    /// Includes interface-injection Mixins and unrunnable/uncertain Mixins.
    pub by_target: BTreeMap<String, Vec<SelectedMixin>>,
    /// True when every class (even one not in `by_target` or `uncertain_targets`) may have unseen
    /// Mixins (e.g., an unattributed count, a counted Mixin member, a tainted plugin whose
    /// `getMixins` is not constantly null, a config added via `Mixins.addConfiguration`, or a
    /// late reselection).
    pub all_uncertain: bool,
    /// Target classes (internal names) explicitly marked uncertain in the handover (including
    /// targets that have no rows in `by_target`).
    pub uncertain_targets: BTreeSet<String>,
}

impl MixinSelection {
    /// Per-class selection view, identical to [`HostContext::mixin_selection`].
    pub fn for_class(&self, class: &str) -> ClassMixinSelection {
        let mixins = self.by_target.get(class).cloned().unwrap_or_default();
        let complete = !self.all_uncertain && !self.uncertain_targets.contains(class);
        let certain = complete && mixins.iter().all(|m| m.certain);
        ClassMixinSelection {
            mixins,
            certain,
            complete,
        }
    }

    /// Whether `class` (internal name) has an exact selection (`self.for_class(class).certain`).
    pub fn is_certain(&self, class: &str) -> bool {
        !self.all_uncertain
            && !self.uncertain_targets.contains(class)
            && self
                .by_target
                .get(class)
                .is_none_or(|ms| ms.iter().all(|m| m.certain))
    }

    /// Whether `by_target.get(class)` is a complete upper bound of every Mixin real Fabric may
    /// weave into `class` (`self.for_class(class).complete`).
    pub fn is_complete(&self, class: &str) -> bool {
        !self.all_uncertain && !self.uncertain_targets.contains(class)
    }

    /// Uncertain target classes that have no mixin rows in `by_target`.
    pub fn uncertain_targets_without_rows(&self) -> BTreeSet<String> {
        self.uncertain_targets
            .iter()
            .filter(|t| !self.by_target.contains_key(t.as_str()))
            .cloned()
            .collect()
    }

    /// Whole-launch view inverted by mixin: `mixin -> { target -> certain }`.
    pub fn by_mixin(&self) -> BTreeMap<String, BTreeMap<String, bool>> {
        let mut out: BTreeMap<String, BTreeMap<String, bool>> = BTreeMap::new();
        for (target, mixins) in &self.by_target {
            let target_ok = !self.all_uncertain && !self.uncertain_targets.contains(target);
            for mixin in mixins {
                let entry = out.entry(mixin.name.clone()).or_default();
                let certain = mixin.certain && target_ok;
                entry
                    .entry(target.clone())
                    .and_modify(|prev| *prev &= certain)
                    .or_insert(certain);
            }
        }
        out
    }
}

impl HostContext<'_, '_> {
    /// M1 (docs/hotspot/mixin.md, "Asking which mixins a class has"): the Mixins real Mixin
    /// selected for `class` (internal name), config plugins' decisions and launch/target
    /// uncertainty included. `None` when the launch installed no selection (or cleared it):
    /// then nothing is known here, which is not the same as an empty list. Answers alone without
    /// asking the JVM, even when `mixins` is empty.
    pub fn mixin_selection(&self, class: &str) -> Option<ClassMixinSelection> {
        self.runtime.mixin_selection(class)
    }

    /// M1 (docs/hotspot/mixin.md, "Asking which mixins a class has"): the launch's complete Mixin
    /// selection across all targets (with per-mixin certainty, `all_uncertain`, and
    /// `uncertain_targets`), or `None` when the launch installed no selection (or cleared it).
    pub fn launch_mixin_selection(&self) -> Option<MixinSelection> {
        self.runtime.launch_mixin_selection()
    }

    /// M1: how many mixins the launch's handover names, and how many of those are known,
    /// or `None` when the launch installed none (see [`Self::mixin_selection`]).
    pub fn launch_mixin_decision_counts(&self) -> Option<(usize, usize)> {
        self.runtime
            .host
            .launch_mixin_decisions()
            .map(|d| d.counts())
    }

    /// Wave 1220 P9: the boxes `VoxelShape.forAllBoxes` hands its consumer for host shape
    /// `shape`, in call order, when the host's shape answers are open for call `m`
    /// (`voxel_shape_gate`); `None` when a selected Mixin may rewrite them or `shape` is no host
    /// shape.
    pub fn shape_boxes(&mut self, m: &MethodRef, shape: &Value) -> Option<Vec<[f64; 6]>> {
        if self.runtime.shape_answer_blocked(m) {
            return None;
        }
        crate::runtime::voxel_shape_view(self.runtime.host, shape).map(|(_, boxes, _)| boxes)
    }

    /// Wave 1220 P9 review P1-2: whether the host's shape answers are open for call `m`
    /// (`voxel_shape_gate`), for a bridge path that reaches a shape model without passing
    /// through `dispatch` (the varargs `Shapes.or`). Closed, the caller counts the call.
    pub fn shape_answer_open(&self, m: &MethodRef) -> bool {
        !self.runtime.shape_answer_blocked(m)
    }

    /// Whether host shape `shape`, which open call `m` answered with on such a path, may be handed
    /// out: the check `dispatch` makes on its own answers. If not, the caller counts the call.
    pub fn shape_handout_open(&self, m: &MethodRef, shape: &Value) -> bool {
        !self.runtime.shape_handout_blocked(m, shape)
    }
}

#[cfg(test)]
impl HostContext<'_, '_> {
    /// The context's host, for tests outside this module (wave 1220 P9's shape gate).
    pub(crate) fn host_for_test(&self) -> &StdHost {
        self.runtime.host
    }
}

#[cfg(test)]
impl<'host> HostContext<'_, 'host> {
    /// The context's runtime, for tests outside this module (wave 1220 P9's shape gate).
    pub(super) fn runtime_for_test(&self) -> &Runtime<'host, StdHost> {
        self.runtime
    }

    /// [`Self::runtime_for_test`], to put it in a state no public call leaves behind.
    pub(super) fn runtime_mut_for_test(&mut self) -> &mut Runtime<'host, StdHost> {
        self.runtime
    }
}

impl HostSession {
    pub fn new(jar: NativeJar, mut host: StdHost, routes: Arc<Routes>) -> Self {
        host.watch_vanilla_block_items();
        let backing = Box::new(Backing {
            jar,
            host,
            callbacks: CallbackInfos::new(),
        });
        let mut session = Self {
            runtime: None,
            backing: BackingAllocation(std::ptr::NonNull::from(Box::leak(backing))),
            routes,
            poisoned: None,
            streams: None,
            mixin_state_key: None,
            io_paths_swept: false,
            #[cfg(debug_assertions)]
            collection_point_count: 0,
            #[cfg(debug_assertions)]
            verify_every: DEFAULT_COLLECTION_POINT_VERIFY_EVERY,
        };
        session.open();
        session
    }

    fn open(&mut self) {
        assert!(self.runtime.is_none());
        // SAFETY: the previous Runtime has been dropped. No references into
        // backing are exposed independently of borrowing this session. Moving
        // the session moves only the pointer. The private 'static lifetime
        // ends before backing is reborrowed or freed, including on unwind.
        let backing = unsafe { &mut *self.backing.0.as_ptr() };
        self.mixin_state_key = MixinStateKey::of(&backing.host);
        self.io_paths_swept = false;
        let mut runtime = backing.jar.persistent_runtime(
            &mut backing.host,
            &mut backing.callbacks,
            &ExecutionBudget::UNBOUNDED,
        );
        runtime.adopt_resident_heap();
        if let Some(streams) = self.streams.take() {
            runtime.restore_stream_tables(streams);
        }
        self.runtime = Some(Box::new(runtime));
    }

    /// Short borrow for one or more JNI calls. This builds no runtime or heap.
    pub fn enter(&mut self) -> HostContext<'_, 'static> {
        HostContext {
            runtime: self.runtime.as_deref_mut().expect("open model session"),
            routes: &self.routes,
            poisoned: Some(&mut self.poisoned),
        }
    }

    /// Why the session stopped answering, if a panic unwound out of one of its calls (see
    /// the `poisoned` field).
    pub fn poisoned(&self) -> Option<&str> {
        self.poisoned.as_deref()
    }

    /// The error every call of a poisoned session answers.
    fn poisoned_error(why: &str) -> NativeError {
        NativeError::Metadata(format!(
            "model session poisoned by an earlier panic, refusing: {why}"
        ))
    }

    /// The session's route table, to read an index against it or to hand the
    /// same table to the session that follows this one.
    pub fn routes(&self) -> &Arc<Routes> {
        &self.routes
    }

    /// The session's route table, to bind a member the first time an embedder
    /// calls it (H2, `docs/hotspot/bridge.md`). `None` while any other owner
    /// shares the table: a route bound then would be missing from its copy.
    pub fn routes_mut(&mut self) -> Option<&mut Routes> {
        Arc::get_mut(&mut self.routes)
    }

    /// The host, mutably, for as long as the session is borrowed: for an
    /// embedder that makes host calls of its own between model calls, such as a
    /// native bridge's direct paths and its counting checks.
    pub fn host_mut(&mut self) -> &mut StdHost {
        self.runtime
            .as_deref_mut()
            .expect("open model session")
            .host
    }

    /// The host, read only, while the session is open.
    pub fn host(&self) -> Option<&StdHost> {
        self.runtime.as_deref().map(|runtime| &*runtime.host)
    }

    /// M1 (docs/hotspot/mixin.md, "Plugin decisions"): from now on the runtime Mixin index
    /// answers from the launch's real Mixin selection ([`crate::runtime::LaunchMixinDecisions`]), read
    /// from the JVM once Mixin has selected. The session's runtime drops its index so the next
    /// question builds one under the new decisions (and their cache key).
    pub fn follow_launch_mixin_decisions(&mut self, decisions: crate::runtime::LaunchMixinDecisions) {
        let runtime = self.runtime.as_deref_mut().expect("open model session");
        runtime.host.set_launch_mixin_decisions(decisions);
        runtime.mixin_index.follow_launch_decisions(&*runtime.host);
    }

    /// M1: clear installed launch Mixin decisions, returning `mixin_selection` and
    /// `launch_mixin_selection` to `None`.
    pub fn clear_launch_mixin_decisions(&mut self) {
        let runtime = self.runtime.as_deref_mut().expect("open model session");
        runtime.host.clear_launch_mixin_decisions();
        runtime.mixin_index.follow_launch_decisions(&*runtime.host);
    }

    /// H6 (docs/hotspot/sandbox.md, "File streams"): run `f` against the host with this
    /// session's virtual files published to it first and adopted back after. The sandbox
    /// answers whole-file `Files` and `File` calls in a runtime of their own over the host;
    /// without this they would read the files the session had when it opened, and the
    /// session's next store would put its stale copy back over what they wrote.
    pub fn with_host_io<R>(&mut self, f: impl FnOnce(&mut StdHost) -> R) -> Result<R, NativeError> {
        let runtime = self.runtime.as_deref_mut().expect("open model session");
        // The runs `f` makes see the session's files (shared, `cow_io`: no copy) and only the
        // `io_paths` rows they can use, which they may change; those come back after.
        // - A closed stream's row stays in `io_paths` until Java collects the stream; the other
        //   runtime has no `io_closed` to tell it apart from an open one (review round 2: a
        //   whole-file write under an open writer is counted there). It does not see them.
        // - Realpack-r15: nor the path rows of the session's `File` objects. Every one a mod
        //   made stays until a collection point, which a Fabric launch never reaches, and
        //   lending them made each call cost the whole launch's `File`s so far (scale.md,
        //   "with_host_io's cost"). The runs cannot name one (sandbox.md, "No nested run
        //   writes a session object"), and every scan of `io_paths` skips `File` rows.
        let lent = lendable_io_paths(&runtime.io_paths, &runtime.io_closed);
        let lent_keys: Vec<String> = lent.keys().cloned().collect();
        runtime.host.store_persistent_io_state(
            lent,
            runtime.io_files.clone(),
            runtime.io_file_bytes.clone(),
            runtime.io_dirs.clone(),
        )?;
        // Realpack-r14: the session holds the resident heap, so a run `f` makes over the host
        // adopts an empty one and stores its own. Its store must not collect: the collection's
        // roots would miss every object of this session and prune their host rows (mutable
        // collections, iterators) and mark their numbers freed. The runs number past this
        // session's objects through the host's allocation floor (`Host::allocation_floor`).
        // The numbers the runs `f` makes start here: what they own (r14 review B1).
        let (objects, arrays) = runtime.host.allocation_floor();
        let floor = (
            objects.max(runtime.next_object),
            arrays.max(runtime.next_array),
        );
        let paused = runtime.host.collections_paused;
        runtime.host.pause_collections(true);
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(runtime.host)));
        runtime.host.pause_collections(paused);
        let result = result.unwrap_or_else(|panic| std::panic::resume_unwind(panic));
        // What those runs stored and own (an object a `File` call made and answered) joins
        // this session's heap, never their sentinels ([`Runtime::adopt_nested_deposits`]).
        runtime.adopt_nested_deposits(floor);
        let (paths, files, file_bytes, dirs) = runtime.host.persistent_io_state_shared();
        if !lent_keys.is_empty() {
            for key in lent_keys {
                runtime.io_paths.remove(&key);
            }
        }
        if !paths.is_empty() {
            runtime
                .io_paths
                .extend((*paths).iter().map(|(k, v)| (k.clone(), v.clone())));
        }
        runtime.io_files = files;
        runtime.io_file_bytes = file_bytes;
        runtime.io_dirs = dirs;
        self.io_paths_swept = false;
        Ok(result)
    }

    fn store(&mut self) -> Result<(), NativeError> {
        let mut runtime = self.runtime.take().expect("open model session");
        self.streams = Some(runtime.take_stream_tables());
        let class_state = runtime.persist_class_state();
        let io_state = runtime.persist_io_state();
        runtime.persist_resident_heap()?;
        class_state.and(io_state)
    }

    /// Configure the cadence of the debug-build full-rebuild comparison inside
    /// [`Self::collection_point`]. Passing `1` checks every tick; `0` disables it.
    #[cfg(debug_assertions)]
    pub fn set_collection_point_verify_every(&mut self, every: u64) {
        self.verify_every = every;
    }

    /// Tick boundary. Persist rooted state, run the interpreter's threshold
    /// check, and keep the resulting heap in place, including after a capacity error.
    pub fn collection_point(&mut self) -> Result<(), NativeError> {
        if let Some(why) = &self.poisoned {
            return Err(Self::poisoned_error(why));
        }
        let result = self.collection_point_in_place();
        #[cfg(debug_assertions)]
        {
            self.collection_point_count = self.collection_point_count.saturating_add(1);
            if self.verify_every != 0
                && self
                    .collection_point_count
                    .is_multiple_of(self.verify_every)
            {
                self.verify_collection_point_matches_full_rebuild(&result);
            }
        }
        result
    }

    /// In-place tick boundary with identical semantics to `let r = self.store(); self.open(); r`
    /// without dropping/rebuilding `Box<Runtime>`, moving `StreamTables`, or deep-cloning
    /// unchanged CoW tables (`io_paths`, `io_files`, `io_file_bytes`, `io_dirs`,
    /// `static_fields`, `initialized_classes`).
    fn collection_point_in_place(&mut self) -> Result<(), NativeError> {
        let runtime = self.runtime.as_deref_mut().expect("open model session");

        // 1. Class state (`persist_class_state` + `persistent_class_state_shared`).
        let class_state = runtime.sync_class_state_in_place();

        // 2. Virtual I/O state (`io_sweep_text_readers` + `store_persistent_io_state_shared`).
        //    Note: `HostSession::store()` moves `StreamTables` (including `io_stream_paths`) out
        //    before calling `persist_io_state()`, so the open-stream poisoning loop never runs on
        //    a session collection point; the 15 stream tables stay in place untouched.
        let io_state = runtime.sync_io_state_in_place(&mut self.io_paths_swept);

        // 3. Resident heap threshold check + conditional GC (`persist_resident_heap` +
        //    `adopt_resident_heap`), running even if `class_state` or `io_state` errored, with
        //    heap errors taking precedence — matching `HostSession::store()`.
        let heap_state = runtime.sync_resident_heap_in_place(&mut self.io_paths_swept);

        // 4. Reset all 21 ephemeral per-runtime fields, clear per-runtime shape/hook memos, and
        //    re-assert `unknown_value_markers = true` on `host`.
        runtime.reset_ephemeral_for_collection_point();

        // 5. Refresh host-derived snapshots (`linked`, `mixin_index`) only when an input changed.
        if let Some(table) = runtime.host.linked_class_table() {
            if !Arc::ptr_eq(&runtime.linked, table) {
                runtime.linked = Arc::clone(table);
            }
        } else if !runtime.linked.is_empty() {
            runtime.linked = Default::default();
        }
        let current_key = MixinStateKey::of(runtime.host);
        let launch_matches = match (
            &runtime.mixin_index.launch,
            runtime.host.launch_mixin_decisions(),
        ) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if current_key.is_none() || self.mixin_state_key != current_key || !launch_matches {
            // SAFETY: `Backing::jar` is immutable for the life of `Backing` and disjoint from
            // `Backing::host` and `Backing::callbacks` borrowed by `runtime`.
            let jar = unsafe { &(*self.backing.0.as_ptr()).jar };
            runtime.mixin_index = interface_mixins::RuntimeMixinState::from_jar(jar, runtime.host);
            self.mixin_state_key = current_key;
        }

        heap_state?;
        class_state.and(io_state)
    }

    /// Debug-build parity check: snapshot every observable post-`collection_point_in_place` field,
    /// run a full `store()` + `open()` rebuild, and assert both states are identical.
    #[cfg(debug_assertions)]
    fn verify_collection_point_matches_full_rebuild(
        &mut self,
        fast_result: &Result<(), NativeError>,
    ) {
        let before = {
            let rt = self.runtime.as_deref().expect("open model session");
            CollectionPointSnapshot::capture(rt)
        };
        assert!(
            before.ephemeral_clean,
            "in-place collection_point left ephemeral runtime fields dirty"
        );
        // Only run the idempotent second store+open on Ok: an Err (e.g. resident heap over
        // 2*MAX_RESIDENT_ARRAYS) would trigger a second GC and increment `collection_count()`.
        if fast_result.is_ok() {
            let rebuild_result = self.store();
            self.open();
            assert!(
                rebuild_result.is_ok(),
                "full rebuild failed after in-place collection_point succeeded: {rebuild_result:?}"
            );
            let after = {
                let rt = self.runtime.as_deref().expect("open model session");
                CollectionPointSnapshot::capture(rt)
            };
            assert_eq!(
                before, after,
                "in-place collection_point diverged from full store()+open() rebuild"
            );
        }
    }

    /// [`Self::finish`], keeping the open streams' tables for the session that replaces this
    /// one mid-run ([`Self::adopt_streams`]): a route bound mid-run must not close, rewind
    /// or forget a stream Java still holds. A poisoned session hands nothing on, as
    /// [`Self::finish`].
    pub fn finish_keeping_streams(mut self) -> Result<(StdHost, SessionStreams), NativeError> {
        if let Some(why) = &self.poisoned {
            return Err(Self::poisoned_error(why));
        }
        self.store()?;
        let streams = SessionStreams(self.streams.take());
        // SAFETY: store dropped the last runtime borrowing the allocation.
        let backing = unsafe { self.backing.0.as_mut() };
        Ok((std::mem::take(&mut backing.host), streams))
    }

    /// Take over the stream tables [`Self::finish_keeping_streams`] kept.
    pub fn adopt_streams(&mut self, streams: SessionStreams) {
        if let Some(tables) = streams.0 {
            self.runtime
                .as_deref_mut()
                .expect("open model session")
                .restore_stream_tables(tables);
        }
    }

    /// Commit the last tick and recover the host for ordinary interpreter use.
    ///
    /// A poisoned session stores nothing and gives no host back: what a panic left is not
    /// handed on to run again.
    pub fn finish(mut self) -> Result<StdHost, NativeError> {
        if let Some(why) = &self.poisoned {
            return Err(Self::poisoned_error(why));
        }
        self.store()?;
        // SAFETY: store dropped the last runtime borrowing the allocation.
        let backing = unsafe { self.backing.0.as_mut() };
        Ok(std::mem::take(&mut backing.host))
    }
}

#[cfg(debug_assertions)]
#[derive(Debug, PartialEq)]
struct CollectionPointSnapshot {
    ephemeral_clean: bool,
    static_fields: BTreeMap<String, Value>,
    host_static_fields: BTreeMap<String, Value>,
    initialized_classes: BTreeSet<String>,
    host_initialized_classes: BTreeSet<String>,
    io_paths: BTreeMap<String, String>,
    host_io_paths: BTreeMap<String, String>,
    io_files: BTreeMap<String, String>,
    host_io_files: BTreeMap<String, String>,
    io_file_bytes: BTreeMap<String, Vec<u8>>,
    host_io_file_bytes: BTreeMap<String, Vec<u8>>,
    io_dirs: BTreeSet<String>,
    host_io_dirs: BTreeSet<String>,
    fields: BTreeMap<String, Value>,
    arrays_len: usize,
    string_builders: BTreeMap<String, String>,
    enum_constants: BTreeMap<String, (String, i32)>,
    next_object: usize,
    next_array: usize,
    heap_flags: u8,
    allocation_floor: (usize, usize),
    heap_live: usize,
    heap_collections: usize,
    retained_count: usize,
    freed_ranges: usize,
    stream_table_lens: [usize; 15],
    linked_cache_id: u64,
    mixin_side: Option<MixinSide>,
    mixin_launch_present: bool,
    mixin_cache_ptr: usize,
    unknown_value_markers_enabled: bool,
    unknown_host_call_count: usize,
}

#[cfg(debug_assertions)]
impl CollectionPointSnapshot {
    fn capture(rt: &Runtime<'_, StdHost>) -> Self {
        let ephemeral_clean = rt.calls == 0
            && rt.instructions == 0
            && rt.streams.is_empty()
            && rt.next_stream == 0
            && rt.pipelines.is_empty()
            && rt.counted_strings.is_empty()
            && rt.identity_collections.is_default()
            && rt.string_pool.is_empty()
            && rt.gson_writers.is_empty()
            && rt.string_builder_capacities.is_empty()
            && rt.scanners.is_empty()
            && rt.watch.is_empty()
            && rt.annotations.is_empty()
            && rt.next_annotation == 0
            && rt.pending_skipped_new.is_empty()
            && rt.stream_plan.is_empty()
            && rt.store_verdict.borrow().is_none()
            && rt.depth == 0
            && rt.next_frame_id == 0
            && rt.shape_extraction.is_none()
            && !rt.check_shape_probes
            && rt.mixin_index.shape_site.is_none()
            && rt.mixin_index.block_hooks.is_empty()
            && rt.mixin_index.shape_verdicts.is_empty();
        // Only compare `mixin_cache_ptr` when class precedence is cacheable (`Some`), because
        // `from_jar` allocates a fresh `Arc<SharedRuntimeCache>` when precedence is `None`.
        let mixin_cache_ptr = if rt.host.class_precedence_key().is_some() {
            Arc::as_ptr(&rt.mixin_index.cache) as usize
        } else {
            0
        };
        Self {
            ephemeral_clean,
            static_fields: (*rt.static_fields).clone(),
            host_static_fields: (*rt.host.persistent_static_fields).clone(),
            initialized_classes: (*rt.initialized_classes).clone(),
            host_initialized_classes: (*rt.host.persistent_initialized_classes).clone(),
            io_paths: (*rt.io_paths).clone(),
            host_io_paths: (*rt.host.io_paths).clone(),
            io_files: (*rt.io_files).clone(),
            host_io_files: (*rt.host.io_files).clone(),
            io_file_bytes: (*rt.io_file_bytes).clone(),
            host_io_file_bytes: (*rt.host.io_file_bytes).clone(),
            io_dirs: (*rt.io_dirs).clone(),
            host_io_dirs: (*rt.host.io_dirs).clone(),
            fields: rt.fields.clone(),
            arrays_len: rt.arrays.len(),
            string_builders: rt.string_builders.clone(),
            enum_constants: rt.enum_constants.clone(),
            next_object: rt.next_object,
            next_array: rt.next_array,
            heap_flags: rt.heap_flags,
            allocation_floor: rt.host.allocation_floor,
            heap_live: rt.host.heap.live,
            heap_collections: rt.host.collection_count(),
            retained_count: rt.host.retained_count(),
            freed_ranges: rt.host.freed_object_ranges(),
            stream_table_lens: [
                rt.string_readers.len(),
                rt.reader_positions_unknown.len(),
                rt.io_stream_paths.len(),
                rt.io_stream_wraps.len(),
                rt.io_counted_streams.len(),
                rt.io_touched_streams.len(),
                rt.io_channel_streams.len(),
                rt.io_writers.len(),
                rt.io_closed.len(),
                rt.io_retired_readers.len(),
                rt.io_writer_bytes.len(),
                rt.io_stream_positions.len(),
                rt.io_writer_charsets.len(),
                rt.io_writer_sinks.len(),
                rt.counted_text_objects.len(),
            ],
            linked_cache_id: rt.linked.cache_id(),
            mixin_side: rt.mixin_index.side,
            mixin_launch_present: rt.mixin_index.launch.is_some(),
            mixin_cache_ptr,
            unknown_value_markers_enabled: rt.host.emit_unknown_value_markers,
            unknown_host_call_count: rt.host.unknown_host_call_count(),
        }
    }
}

/// Open the heap once for a sequence of calls, then return it to the host.
/// Mutations made before a Java exception are committed too. The result is
/// rooted through the final heap store. Use [`HostContext::retain`] for other
/// live external handles when returning to the interpreter between sessions.
pub fn with_host_context(
    jar: &NativeJar,
    host: &mut StdHost,
    routes: &Routes,
    action: impl FnOnce(&mut HostContext<'_, '_>) -> Result<Value, NativeError>,
) -> Result<Value, NativeError> {
    jar.with_persistent_runtime(host, &[], |runtime| {
        action(&mut HostContext {
            runtime,
            routes,
            poisoned: None,
        })
    })
}

impl HostContext<'_, '_> {
    pub fn host(&self) -> &StdHost {
        self.runtime.host
    }

    /// Bind the constructor check to the effective Mixin bytes in the selection.
    pub fn category_capacity_edit(
        &self,
        r: &MethodRef,
    ) -> Option<entity_builder::CategoryCapacityEdit> {
        let files = self
            .host()
            .entity_mixins(entity_builder::MOB_CATEGORY)?
            .iter()
            .map(|edit| self.runtime.mixin_class(&edit.summary.mixin))
            .collect::<Option<Vec<_>>>()?;
        let proof = self.host().category_capacity_edit(r, &files)?;
        // The bridge asks for the same proof of a dependency again, to check it live.
        if proof.initialization_dependencies().any(|name| {
            (self.runtime.mixed_for_proof(name)
                || self.host().entity_owner_hooked(name)
                || !self.host().pack_mixin_configs(name).is_empty())
                && self.factory_helper_edit(r, name).is_none()
        }) {
            return None;
        }
        Some(proof)
    }

    /// Bind a proof of `helper_mixins` to the bytes this session has of each file it pins.
    pub fn factory_helper_edit(
        &self,
        r: &MethodRef,
        owner: &str,
    ) -> Option<entity_builder::HelperEdit> {
        let proof = self.host().helper_edit(r, owner)?;
        let same = |file: Option<&ClassFile>, sha256: &str| {
            file.is_some_and(|file| {
                crate::runtime::graph_mixins::digest(sha256) == Some(blocks::sha256::sha256(&file.raw))
            })
        };
        let known = proof
            .edited()
            .flat_map(|(_, pins)| pins)
            .all(|pin| same(self.runtime.mixin_class(pin.mixin), pin.sha256))
            && proof
                .used()
                // The session omits Fabric interfaces. Only a live proof checks them.
                // verified_helper_edit hashes every used file through the launch loader.
                .filter(|(name, _)| !(proof.before_freeze() && name.starts_with("net/fabricmc/")))
                .all(|(name, sha256)| same(self.runtime.class(name), sha256))
            && !proof.dependencies().any(|name| {
                self.runtime.mixed_for_proof(name)
                    || self.host().entity_owner_hooked(name)
                    || !self.host().pack_mixin_configs(name).is_empty()
            });
        known.then_some(proof)
    }

    /// The same for the proof about `EntityType`. Each other companion still needs its own proof.
    ///
    /// The session does not index platform classes, so the bytes of Fabric's own interface are
    /// not checked here. A gate has to read every file of `EntityTypeEdit::used` from the loader.
    pub fn entity_type_edit(&self, r: &MethodRef) -> Option<entity_builder::EntityTypeEdit> {
        let proof = self.host().entity_type_edit(r)?;
        let same = |file: Option<&ClassFile>, sha256: &str| {
            file.is_some_and(|file| {
                crate::runtime::graph_mixins::digest(sha256) == Some(blocks::sha256::sha256(&file.raw))
            })
        };
        let known = proof
            .mixins()
            .all(|(name, sha256)| same(self.runtime.mixin_class(name), sha256))
            && proof
                .used()
                .filter(|(name, _)| !crate::runtime::is_platform_class(name))
                .all(|(name, sha256)| same(self.runtime.class(name), sha256))
            && proof
                .plugins()
                .all(|(name, sha256)| same(self.runtime.class(&name.replace('.', "/")), sha256))
            && !proof.dependencies().any(|name| {
                self.runtime.mixed_for_proof(name)
                    || self.host().entity_owner_hooked(name)
                    || !self.host().pack_mixin_configs(name).is_empty()
            });
        known.then_some(proof)
    }

    /// w1220-p1b: the runtime's own game-Mixin selection, `mixin → targets` (internal
    /// names), over every jar's configs (`Runtime::selected_game_mixins`), for
    /// [`crate::runtime::game_mixin_gate`].
    pub fn selected_game_mixins(&self) -> BTreeMap<String, BTreeSet<String>> {
        self.runtime.selected_game_mixins()
    }

    /// A held type may be observed even when no selected Mixin refers to it.
    /// Only pass ordinary internal class names from the archive to a loader.
    /// Other versioned entries stay unresolved in the runtime.
    pub fn versioned_type_names(&self) -> BTreeSet<String> {
        self.runtime
            .classes
            .versioned
            .union(&self.runtime.linked.versioned)
            .filter(|name| !name.contains('.') && is_java_binary_name(&name.replace('/', ".")))
            .cloned()
            .collect()
    }

    /// w1220-p1b: every loaded jar's Mixin configs, for [`crate::runtime::Selection::plugin_configs`].
    pub fn mixin_configs(&self) -> Vec<crate::runtime::MixinConfig> {
        self.runtime.mixin_configs()
    }

    /// Install the same live level, clock and server facts used by game listeners.
    pub fn set_game_event_firing(&mut self, firing: Option<events::EventFiring>) {
        self.runtime.host.set_game_event_firing(firing);
    }

    /// Keep an externally held handle live through subsequent heap stores.
    pub fn retain(&mut self, value: &Value) {
        self.runtime.host.retain(value);
    }

    pub fn release(&mut self, value: &Value) {
        self.runtime.host.release(value);
    }

    /// H6: the Java stream that stood for `value` is gone. Release the hold the embedder
    /// took when it made the stream ([`Self::retain`]) and drop the stream's rows from the
    /// session's `java.io` tables. The file it wrote stays.
    pub fn forget_stream(&mut self, value: &Value) {
        if let Some(marker) = expect_ref(value) {
            let marker = marker.clone();
            self.runtime.forget_stream_rows(&marker);
        }
        self.runtime.host.release(value);
    }

    /// Import a verified Java array's elements, in index order. The bridge is
    /// responsible for synchronizing Java writes before a model observes them.
    pub fn array(&mut self, descriptor: &str, elements: Vec<Value>) -> Result<Value, NativeError> {
        if !descriptor.starts_with('[')
            || !descriptor_fits_classfile(descriptor)
            || !valid_field_descriptor(descriptor)
        {
            return Err(NativeError::Metadata(format!(
                "invalid array descriptor {descriptor}"
            )));
        }
        Ok(self.runtime.new_array_value(descriptor, elements))
    }

    /// Elements of a runtime-owned array. An opaque handle has no readable row.
    pub fn array_elements<'a>(&'a self, array: &Value) -> Option<Cow<'a, [Value]>> {
        self.runtime.owned_array(array)
    }

    /// Left and right values of a runtime-owned `org/apache/commons/lang3/tuple/ImmutablePair`
    /// built by `ModConfigSpec.Builder#configure` (`mod_config_spec.rs`) or `Pair.of` /
    /// `ImmutablePair.of` (`commons_pair.rs`), so HotSpot can materialize the real parent-loader
    /// `org.apache.commons.lang3.tuple.ImmutablePair`.
    pub fn commons_immutable_pair_parts(&self, marker: &str) -> Option<(Value, Value)> {
        if !marker.starts_with("org/apache/commons/lang3/tuple/ImmutablePair#") {
            return None;
        }
        if let Some(left) = self.runtime.mcs_get(marker, "mcs#left").cloned() {
            let right = self
                .runtime
                .mcs_get(marker, "mcs#right")
                .cloned()
                .unwrap_or(Value::Ref(None));
            return Some((left, right));
        }
        let left_key =
            format!("{marker}|org/apache/commons/lang3/tuple/ImmutablePair#leftLjava/lang/Object;");
        let right_key = format!(
            "{marker}|org/apache/commons/lang3/tuple/ImmutablePair#rightLjava/lang/Object;"
        );
        let left = self.runtime.fields.get(&left_key).cloned()?;
        let right = self
            .runtime
            .fields
            .get(&right_key)
            .cloned()
            .unwrap_or(Value::Ref(None));
        Some((left, right))
    }

    /// Allocate the receiver for a mod object or superclass constructor using
    /// the same number space as all model allocations.
    pub fn allocate(&mut self, class: &str) -> Result<Value, NativeError> {
        self.guarded(|cx| {
            cx.runtime.ensure_initialized(class)?;
            cx.runtime.allocate_new(class)
        })
    }

    /// Only the pinned static declaration calls this. Number the fresh builder
    /// on the same heap as every Java allocation. We retain the factory input,
    /// not default field values. The actual build remains counted.
    #[doc(hidden)]
    pub fn capture_default_food(&mut self, r: &MethodRef) -> Result<Option<Value>, NativeError> {
        if !self.runtime.host.accepts_default_food(r) {
            return Ok(None);
        }
        let builder = self.allocate(food_builder::CONSUMABLE_BUILDER)?;
        Ok(self.runtime.host.open_default_food(r, builder))
    }

    /// Run `body`, which may run the model (class initialisers, interpreted members), unless
    /// the session is poisoned ([`HostSession`]'s `poisoned`), and poison it if a panic
    /// unwinds out of `body`. The panic itself carries on to the caller, which decides how
    /// to count it (Decaf-on-HotSpot's bridge counts it in the launch's verdict); every
    /// later call refuses with an error instead of running on what the unwind left.
    fn guarded<T>(
        &mut self,
        body: impl FnOnce(&mut Self) -> Result<T, NativeError>,
    ) -> Result<T, NativeError> {
        if let Some(Some(why)) = self.poisoned.as_deref() {
            return Err(HostSession::poisoned_error(why));
        }
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| body(self))) {
            Ok(answer) => answer,
            Err(payload) => {
                if let Some(slot) = self.poisoned.as_deref_mut() {
                    let why = payload
                        .downcast_ref::<String>()
                        .cloned()
                        .or_else(|| payload.downcast_ref::<&str>().map(|s| (*s).to_owned()))
                        .unwrap_or_else(|| "a panic without a message".to_owned());
                    *slot = Some(why);
                }
                std::panic::resume_unwind(payload)
            }
        }
    }

    /// Record an unknown host call when HotSpot downgrades a host answer whose exact runtime class
    /// is missing from the shim surface (or blocked by unguarded library defaults) into a `#705`
    /// counted placeholder.
    pub fn record_unknown_host_call(&mut self, r: &MethodRef) -> Result<(), NativeError> {
        self.guarded(|cx| {
            let _ = cx.runtime.host.unknown_host_call(r)?;
            Ok(())
        })?;
        // Review round 7 (F5): a counted call sets the io epoch unless it is file-inert, as
        // every other counted call does (`note_counted_call`). The operands are HotSpot's, so
        // the tier is `Other`.
        self.note_counted_call(r, crate::runtime::OperandTier::Other);
        Ok(())
    }

    /// Answer `value instanceof wanted` for a host carrier whose JVM class is not the
    /// model's exact runtime class (`UnknownClassCarrier`), using the interpreter's own
    /// `HostRef::instance_of` and `ClassHierarchy`. Unknown answers are counted under
    /// `<wanted>#<instanceof>(Ljava/lang/Object;)Z`, matching the interpreter, except the "no" of
    /// a vanilla block that `vanilla_block_lacks_class` proves.
    pub fn carrier_instance_of(
        &mut self,
        value: &Value,
        wanted: &str,
    ) -> Result<bool, NativeError> {
        self.guarded(|cx| {
            refuse_unknown_value(value)?;
            let Value::Host(handle) = value else {
                return Err(NativeError::Metadata(
                    "carrier_instance_of called on non-host value".into(),
                ));
            };
            if handle.instance_of(wanted, &*cx.runtime).is_none()
                && cx.vanilla_block_lacks_class(value, wanted)
            {
                return Ok(false);
            }
            cx.runtime.handle_instance_of(handle, wanted)
        })
    }

    /// Whether the host carrier `value` is an instance of `wanted`, if it is a vanilla block and
    /// that is known. Counts nothing. `injected` names the classes to which a class tweak adds
    /// `wanted`, and `in_game` says that it is a type of this launch's game. The caller has ruled
    /// out that a Mixin adds it.
    pub fn carrier_block_instance(
        &mut self,
        value: &Value,
        wanted: &str,
        injected: Option<&str>,
        in_game: bool,
    ) -> Result<Option<bool>, NativeError> {
        self.guarded(|cx| Ok(cx.vanilla_block_instance(value, wanted, injected, in_game)))
    }

    /// Check `(target) value` for a host carrier whose JVM class is not the model's exact
    /// runtime class (`UnknownClassCarrier`).
    /// - Returns `Ok(None)` when the cast is proven valid (`Some(true)`).
    /// - Returns `Ok(Some(call))` when unknown: `<target>#<checkcast>...` is counted once
    ///   and the caller must refuse with `call` instead of letting HotSpot leak a fake
    ///   carrier `ClassCastException`.
    /// - Returns `Err(UncaughtException(ClassCastException))` when proven invalid (`Some(false)`),
    ///   counting `<target>#<checkcast>...` first when the exact class is unknown (matching
    ///   `HostCast::FailsCounted`).
    pub fn carrier_check_cast(
        &mut self,
        value: &Value,
        target: &str,
    ) -> Result<Option<String>, NativeError> {
        self.guarded(|cx| {
            refuse_unknown_value(value)?;
            if matches!(value, Value::Ref(None)) || target == "java/lang/Object" {
                return Ok(None);
            }
            let Value::Host(handle) = value else {
                return Err(NativeError::Metadata(
                    "carrier_check_cast called on non-host value".into(),
                ));
            };
            let desc = if target.starts_with('[') {
                format!("(Ljava/lang/Object;){target}")
            } else {
                format!("(Ljava/lang/Object;)L{target};")
            };
            let call = format!("{target}#<checkcast>{desc}");
            match handle.instance_of(target, &*cx.runtime) {
                Some(true) => Ok(None),
                Some(false) => {
                    if let Some(exact) = handle.class() {
                        Err(checkcast::class_cast_exception(exact, target))
                    } else {
                        cx.runtime.count_cast(value, target)?;
                        Err(checkcast::cast_failed_counted(target))
                    }
                }
                None => {
                    cx.runtime.count_cast(value, target)?;
                    Ok(Some(call))
                }
            }
        })
    }

    /// Handle `Object.getClass()` on a host carrier whose JVM class is not the model's
    /// exact runtime class (`UnknownClassCarrier`). Always counts
    /// `java/lang/Object#getClass()Ljava/lang/Class;` and returns the call key to refuse
    /// (since no real `Class<?>` exists on the JVM for an unknown or unshimmed class).
    pub fn carrier_get_class(&mut self, value: &Value) -> Result<String, NativeError> {
        self.guarded(|cx| {
            refuse_unknown_value(value)?;
            let r = MethodRef {
                owner: "java/lang/Object".into(),
                name: "getClass".into(),
                descriptor: "()Ljava/lang/Class;".into(),
            };
            let _ = cx.runtime.host.unknown_host_call(&r)?;
            Ok("java/lang/Object#getClass()Ljava/lang/Class;".to_owned())
        })
    }

    /// Invoke a prebound member. A constructor accepts either an already
    /// allocated receiver or `None` for a fresh allocation of its owner.
    pub fn call(
        &mut self,
        id: RouteId,
        receiver: Option<&Value>,
        args: &[Value],
    ) -> Result<Value, NativeError> {
        let result = self.call_keeping_placeholder(id, receiver, args)?;
        // #705: a counted reference result is a placeholder that refuses every use.
        // The bridge must not hand it to Java as a real object, so refuse it here.
        // The call is already counted; the error names it.
        refuse_unknown_value(&result)?;
        Ok(result)
    }

    /// [`Self::call`], except that a counted reference result comes back as its
    /// placeholder (`HostKind::UnknownValue`, naming the counted call) instead of
    /// being refused. Every operand check is the same. For an embedder that hands
    /// Java an object which itself refuses every use of the placeholder: H2's
    /// HotSpot bridge (`docs/hotspot/bridge.md`, "Placeholders"). Anything else
    /// that would hand the value to Java as a real object calls [`Self::call`].
    pub fn call_keeping_placeholder(
        &mut self,
        id: RouteId,
        receiver: Option<&Value>,
        args: &[Value],
    ) -> Result<Value, NativeError> {
        self.guarded(|cx| cx.call_unguarded(id, receiver, args))
    }

    /// As `call_keeping_placeholder`, with a caller-proven file-inert game
    /// implementation. Cover only this route's own single count. Nested calls
    /// still apply the normal epoch rule, as do unknown members and jar code.
    #[doc(hidden)]
    pub fn call_file_inert_game(
        &mut self,
        id: RouteId,
        member: &MethodRef,
        receiver: Option<&Value>,
        args: &[Value],
    ) -> Result<Value, NativeError> {
        if !member.owner.starts_with("net/minecraft/")
            || !self
                .routes
                .entries
                .get(id.index as usize)
                .is_some_and(|route| self.routes.id == id.table && &route.method == member)
        {
            return self.call_keeping_placeholder(id, receiver, args);
        }
        let host = &mut self.runtime.host;
        host.game_file_proof = Some((
            member.clone(),
            host.counted_unknown_calls(),
            host.counted_unknown_method_calls(member),
        ));
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            self.call_keeping_placeholder(id, receiver, args)
        }));
        self.runtime.host.game_file_proof = None;
        result.unwrap_or_else(|panic| std::panic::resume_unwind(panic))
    }

    /// w1220 P5 stage 2: [`Self::record_unknown_host_call`] for a game member the caller proved
    /// file-inert (decaf-hotspot's `game_file_effects::Active::permits`): the count stays, and
    /// the file epoch is left alone when this call added exactly that one count, the rule
    /// `StdHost::file_inert_game_count` applies to a proven routed call. Any other count the call
    /// added marks as usual, and a member outside `net/minecraft/` is never proven here.
    #[doc(hidden)]
    pub fn record_file_inert_game_call(&mut self, member: &MethodRef) -> Result<(), NativeError> {
        if !member.owner.starts_with("net/minecraft/") {
            return self.record_unknown_host_call(member);
        }
        let host = &self.runtime.host;
        let (total, own) = (
            host.counted_unknown_calls(),
            host.counted_unknown_method_calls(member),
        );
        self.guarded(|cx| {
            let _ = cx.runtime.host.unknown_host_call(member)?;
            Ok(())
        })?;
        let host = &self.runtime.host;
        if host.counted_unknown_calls() != total + 1
            || host.counted_unknown_method_calls(member) != own + 1
        {
            self.note_counted_call(member, crate::runtime::OperandTier::Other);
        }
        Ok(())
    }

    /// [`Self::call_keeping_placeholder`]'s body, run by [`Self::guarded`].
    fn call_unguarded(
        &mut self,
        id: RouteId,
        receiver: Option<&Value>,
        args: &[Value],
    ) -> Result<Value, NativeError> {
        let route = self
            .routes
            .entries
            .get(id.index as usize)
            .filter(|_| id.table == self.routes.id)
            .ok_or_else(|| NativeError::Metadata("unknown model route".into()))?;
        self.run_route(route, receiver, args)
    }

    /// H6 (docs/hotspot/sandbox.md, "File streams"): run one JDK member through the
    /// interpreter's own instruction in this session, without a route the embedder bound
    /// up front. The HotSpot sandbox answers JDK file I/O this way, so a stream's state
    /// (its open file, position, closed flag, the bytes it published) lives in the same
    /// runtime tables the interpreter keeps for it, from one JNI call to the next, until
    /// the next collection point. A counted reference result comes back as its
    /// placeholder, as [`Self::call_keeping_placeholder`] returns it.
    ///
    /// The member's call site is built once per process and kept, like a bound route's.
    pub fn call_member(
        &mut self,
        access: Access,
        method: MethodRef,
        receiver: Option<&Value>,
        args: &[Value],
    ) -> Result<Value, NativeError> {
        let route = member_route(access, method)?;
        self.run_route(&route, receiver, args)
    }

    fn run_route(
        &mut self,
        route: &Route,
        receiver: Option<&Value>,
        args: &[Value],
    ) -> Result<Value, NativeError> {
        let m = &route.method;
        let instance = !matches!(
            route.access,
            Access::Static | Access::GetStatic | Access::PutStatic
        );
        if args.len() != route.arguments
            || (route.access != Access::Constructor && receiver.is_some() != instance)
        {
            return Err(NativeError::Metadata(format!("invalid operands for {m:?}")));
        }
        // #705: every instruction that uses a receiver (`invoke*` including a
        // constructor's `invokespecial`, `getfield`, `putfield`) refuses a counted
        // placeholder before it dispatches. Do the same before either path runs.
        if let Some(value) = receiver {
            refuse_unknown_value(value)?;
        }
        self.runtime.refuse_exhausted_allocations(&m.owner)?;
        // A released JNI handle may outlive the fields it named. Refuse before
        // a fluent model can recreate fields on an allocation the GC freed.
        if self.runtime.host.freed_object_ranges() != 0
            || self.runtime.host.freed_menu_objects.ranges() != 0
        {
            for operand in receiver.into_iter().chain(args) {
                self.runtime.refuse_collected(operand, m)?;
            }
        }
        let result = self.dispatch(route, receiver, args)?;
        self.runtime.refuse_exhausted_allocations(&m.owner)?;
        Ok(result)
    }

    fn dispatch(
        &mut self,
        route: &Route,
        receiver: Option<&Value>,
        args: &[Value],
    ) -> Result<Value, NativeError> {
        let m = &route.method;
        // Wave 1220 P9: a shape answer stands for 26.3's shape bytecode only; a selected Mixin
        // that may rewrite it leaves the call counted (`voxel_shape_gate`).
        if crate::runtime::voxel_shape_gate::is_shape_call(m) && self.runtime.shape_answer_blocked(m) {
            return self.runtime.host.unknown_host_call(m);
        }
        let unknown_before = self.runtime.host.counted_unknown_calls();
        let answer = self.dispatch_answer(route, receiver, args)?;
        // The P9 review's backstop (P1-3): whichever producer made it, a host `VoxelShape` is
        // 26.3's class and singletons, which a selected Mixin on the shape package may replace
        // (lithium's `VoxelShapeSimpleCube` for `Shapes.BLOCK`). While the geometry rule is
        // closed, an answer that hands one out uncounted is counted instead, unless `m` is a
        // shape call whose answers under those Mixins were compared with vanilla's.
        if let Value::Host(handle) = &answer
            && handle.kind() == HostKind::VoxelShape
            && self.runtime.host.counted_unknown_calls() == unknown_before
            && self.runtime.shape_handout_blocked(m, &answer)
        {
            return self.runtime.host.unknown_host_call(m);
        }
        Ok(answer)
    }

    /// [`Self::dispatch`] past the shape gates.
    fn dispatch_answer(
        &mut self,
        route: &Route,
        receiver: Option<&Value>,
        args: &[Value],
    ) -> Result<Value, NativeError> {
        let m = &route.method;
        let rt = &mut self.runtime;
        // An empty model jar has no overrides, merged members, or jar class
        // initializers. The two operations that read through references apply
        // the same receiver/array-element uncertainty check as the instruction.
        // The factories neither inspect a collection nor invoke their callback.
        //
        // A direct model answers through the same post-dispatch steps the
        // instruction takes (`finish_invoke_dispatch`, `taint_thrown_call`), so a
        // model that counts (an unmodelled shape in `Shapes.or`) taints what the
        // counted call could reach (#718) and marks its result (#705) exactly as
        // the general route would. Every pattern below requires concrete model
        // operands, so an unknown-value argument always takes the general route.
        // Only that route may store a counted block setting without observing it.
        if let Some(fast) = route.fast
            && rt.can_direct_dispatch(route, fast, receiver, args)
        {
            let op = route.access.invoke_opcode();
            let unknown_before = rt.host.counted_unknown_calls();
            // The per-method baseline builds a key, so only a model that can
            // count pays for it.
            let method_before = fast
                .may_count()
                .then(|| rt.counted_boundary_calls(m, op, receiver));
            let answer = Self::direct(rt, fast, m, receiver, args);
            let method_counted = |rt: &Runtime<'_, StdHost>| {
                if rt.host.counted_unknown_calls() == unknown_before {
                    return false;
                }
                debug_assert!(method_before.is_some(), "{m:?} counted");
                // A model that was not expected to count taints as the method's own count.
                method_before
                    .is_none_or(|before| rt.counted_boundary_calls(m, op, receiver) > before)
            };
            match answer {
                // Nothing counted: of the instruction's post-dispatch steps only the
                // static-graph cache drop applies. No direct model returns an
                // `Optional` or a log4j level array (`resolve` fixes the descriptors),
                // and only a counted answer is marked or taints.
                Ok(Some(value)) if rt.host.counted_unknown_calls() == unknown_before => {
                    debug_assert!(empty_optional_for(&m.descriptor).is_none());
                    rt.invalidate_static_graph_after_known_call(unknown_before, args);
                    return Ok(value);
                }
                Ok(Some(value)) => {
                    let counted = method_counted(rt);
                    return rt.finish_invoke_dispatch(
                        m,
                        false,
                        receiver,
                        args,
                        unknown_before,
                        counted,
                        // These owners are not collections: the instruction takes
                        // no `modCount` token and no synchronized sub-list tag.
                        None,
                        0,
                        value,
                    );
                }
                Ok(None) => {}
                Err(error) => {
                    let counted = method_counted(rt);
                    rt.taint_thrown_call(m, false, counted, receiver, args, unknown_before);
                    return Err(error);
                }
            }
        }
        Self::general(rt, route, receiver, args)
    }

    /// The model a [`DirectModel`] selects, or `None` to take the general route.
    fn direct(
        rt: &mut Runtime<'_, StdHost>,
        fast: DirectModel,
        m: &MethodRef,
        receiver: Option<&Value>,
        args: &[Value],
    ) -> Result<Option<Value>, NativeError> {
        let identifier = |value: &Value| matches!(value, Value::Host(handle) if handle.kind() == HostKind::Identifier);
        Ok(match (fast, receiver, args) {
            (DirectModel::ContentBuilder, None, []) => rt.content_builder_call(m, None, args)?,
            (DirectModel::StringCodec, None, [Value::Int(_)]) => {
                stream_codec::static_call(m, args, rt.host.is_neoforge_game_classes())
            }
            (DirectModel::LoadedSpec, Some(v), [])
                if jar_object::object_class(v) == Some(m.owner.as_str())
                    && rt.uncertain_identity_root(v, m).is_none() =>
            {
                jar_object::object_key(v).and_then(|key| rt.mcs_loaded_answer(key))
            }
            (DirectModel::ShapeUnion, None, [Value::Host(shape), rest])
                if shape.kind() == HostKind::VoxelShape =>
            {
                rt.pull_array_views();
                let shapes_ok = rt.owned_array(rest).is_some_and(|values| {
                    values.iter().all(|v| {
                        matches!(v, Value::Host(h) if h.kind() == HostKind::VoxelShape)
                            && rt.uncertain_identity_root(v, m).is_none()
                    })
                });
                if shapes_ok {
                    rt.shape_union(m, args)?
                } else {
                    None
                }
            }
            // Only an identifier, or a string, is an operand the host knows.
            // Anything else keeps the full instruction.
            (DirectModel::IdentifierText, receiver, args)
                if receiver.is_none_or(identifier)
                    && args
                        .iter()
                        .all(|arg| matches!(arg, Value::Ref(_)) || identifier(arg))
                    && !rt.has_any_uncertain_collection() =>
            {
                Some(rt.plain_host_call(m, receiver, args)?)
            }
            (DirectModel::RegistryContains, Some(receiver @ Value::Host(registry)), [key])
                if registry.kind() == HostKind::Registry
                    && identifier(key)
                    && !rt.has_any_uncertain_collection() =>
            {
                Some(rt.plain_host_call(m, Some(receiver), args)?)
            }
            // The loader's instance is a handle the host minted, and these
            // getters take no argument.
            (DirectModel::FabricLoader, receiver, [])
                if receiver.is_none_or(|receiver| {
                    matches!(receiver, Value::Host(instance) if instance.kind() == HostKind::FabricLoaderInstance)
                }) && !rt.has_any_uncertain_collection() =>
            {
                Some(rt.plain_host_call(m, receiver, args)?)
            }
            (DirectModel::ComponentText, None, [Value::Ref(_)])
                if !rt.has_any_uncertain_collection() =>
            {
                rt.invoke_text(m, None, args, "", "")?
            }
            (DirectModel::ComponentText, Some(v), [])
                if host_component::is_component(v) && !rt.has_any_uncertain_collection() =>
            {
                rt.invoke_text(m, Some(v), args, "", "")?
            }
            (DirectModel::Vec3iCoord, Some(v), [])
                if matches!(
                    jar_object::object_class(v),
                    Some(
                        "net/minecraft/core/Vec3i"
                            | "net/minecraft/core/BlockPos"
                            | "net/minecraft/core/BlockPos$MutableBlockPos"
                    )
                ) && rt.uncertain_identity_root(v, m).is_none() =>
            {
                rt.jar_vec3i_coord(v, &m.name).map(Value::Int)
            }
            (DirectModel::Vec3iCoord, Some(receiver @ Value::Host(pos)), [])
                if pos.kind() == HostKind::GameValue
                    && pos.key().starts_with(server_values::BLOCK_POS)
                    && matches!(
                        m.owner.as_str(),
                        "net/minecraft/core/BlockPos" | "net/minecraft/core/Vec3i"
                    )
                    && !rt.has_any_uncertain_collection() =>
            {
                Some(rt.plain_host_call(m, Some(receiver), args)?)
            }
            _ => None,
        })
    }

    /// The interpreter's own instruction, run from the route's prepared call site.
    fn general(
        rt: &mut Runtime<'_, StdHost>,
        route: &Route,
        receiver: Option<&Value>,
        args: &[Value],
    ) -> Result<Value, NativeError> {
        let m = &route.method;
        let file = route.site()?;
        let allocated;
        let receiver = if route.access == Access::Constructor && receiver.is_none() {
            rt.ensure_initialized(&m.owner)?;
            allocated = rt.allocate_new(&m.owner)?;
            Some(&allocated)
        } else {
            receiver
        };
        let mut values;
        let operands = if let Some(v) = receiver {
            values = Vec::with_capacity(args.len() + 1);
            values.push(v.clone());
            values.extend_from_slice(args);
            &values
        } else {
            args
        };
        rt.check_shape_probes =
            rt.host.has_retained_shape_probes() || operands.iter().any(is_shape_probe);
        // The frame below reaches the shape gate for interpreted bytecode, which is stricter than
        // `dispatch`'s. Name the call, so that gate can tell it from one a jar body makes.
        let site = (crate::runtime::voxel_shape_gate::is_shape_call(m) && rt.has_game_member_mixins())
            .then(|| (rt.depth + 1, m.clone()));
        let outer = std::mem::replace(&mut rt.mixin_index.shape_site, site);
        let answer = rt.run_site_frame(
            m,
            operands,
            &file.name,
            &file.methods[0].descriptor,
            Some(file),
        );
        rt.mixin_index.shape_site = outer;
        answer
    }
}

/// The prefix of every session `File` object's `io_paths` row (`java/io/File#<n>`).
const FILE_ROW_PREFIX: &str = "java/io/File#";

/// The `io_paths` rows [`HostSession::with_host_io`] lends the runs it makes: every row but a
/// closed stream's and a `File` object's. Costs the lent rows (open streams and marks, a
/// handful), not the session's `File`s: their rows are one key range, skipped whole.
fn lendable_io_paths(
    paths: &BTreeMap<String, String>,
    closed: &BTreeSet<String>,
) -> BTreeMap<String, String> {
    use std::ops::Bound;
    // `$` follows `#`: the range holds exactly the keys that start with the prefix.
    let end = "java/io/File$";
    paths
        .range::<str, _>((Bound::Unbounded, Bound::Excluded(FILE_ROW_PREFIX)))
        .chain(paths.range::<str, _>((Bound::Included(end), Bound::Unbounded)))
        .filter(|(marker, _)| !closed.contains(marker.as_str()))
        .map(|(marker, path)| (marker.clone(), path.clone()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::runtime::events::{EventContext, EventFacade, EventFiring, GameEvent};

    #[test]
    fn immediate_version_answers_require_a_live_certain_26_3_session() {
        fn seeded(version: &str, rows: &[String]) -> StdHost {
            let mut host = StdHost::new().with_game_version(version);
            host.set_launch_mixin_decisions(LaunchMixinDecisions::parse(rows).unwrap());
            host.install_game_mixins(GameMixins::Selected(Arc::new(Selection::default())));
            host
        }
        let current = host_neoforge_loader::world_version("26.3");
        let fresh = host_neoforge_loader::world_version_fresh("26.3");
        let mut host = seeded("26.3", &[]);
        assert!(host.exact_version_query(None));
        assert!(host.exact_version_query(Some(&current)));
        assert!(!host.exact_version_query(Some(&fresh)));
        assert!(!host.exact_version_query(Some(&Value::Ref(None))));
        assert!(!host.exact_version_query(Some(&host_neoforge_loader::world_version("26.2"))));
        host.set_resource_key_pre_launch(true);
        assert!(host.exact_version_query(None));
        assert!(!host.exact_version_query(Some(&current)));
        host.set_resource_key_pre_launch(false);
        assert!(host.exact_version_query(Some(&current)));
        host.note_late_selection();
        for h in [
            host,
            seeded("26.2", &[]),
            seeded("26.3", &["*\tglobal".into()]),
            StdHost::new().with_game_version("26.3"),
        ] {
            assert!(!h.exact_version_query(None));
            assert!(!h.exact_version_query(Some(&current)));
        }
        for owner in [
            "net/minecraft/SharedConstants",
            "net/minecraft/DetectedVersion",
            "net/minecraft/WorldVersion",
            "net/minecraft/WorldVersion$Simple",
            "net/minecraft/world/level/storage/DataVersion",
            "net/minecraft/server/packs/metadata/pack/PackFormat",
        ] {
            let h = seeded("26.3", &[format!("?\t{owner}")]);
            assert!(!h.exact_version_query(None), "{owner}");
            assert!(!h.exact_version_query(Some(&current)), "{owner}");
        }
    }

    #[test]
    fn pack_format_requires_the_seeded_world_version_and_a_known_pack_type() {
        let current = host_neoforge_loader::world_version("26.3");
        let detected = host_neoforge_loader::world_version_fresh("26.3");
        let host = StdHost::new().with_game_version("26.3");
        let pack = |name: &str| {
            Value::Ref(Some(format!(
                "enum/net/minecraft/server/packs/PackType/{name}"
            )))
        };
        let client = pack("CLIENT_RESOURCES");
        let server = pack("SERVER_DATA");
        for version in [&current, &detected] {
            assert_eq!(host.world_pack_format(version, &client), Some((97, 1)));
            assert_eq!(host.world_pack_format(version, &server), Some((121, 0)));
            assert_eq!(
                host.world_pack_format(version, &pack("SERVER_DATA/extra")),
                None
            );
            assert_eq!(host.world_pack_format(version, &Value::Ref(None)), None);
            let lookalike = Value::Host(HostRef::new(
                HostKind::JarObject,
                "enum/net/minecraft/server/packs/PackType/SERVER_DATA",
            ));
            assert_eq!(host.world_pack_format(version, &lookalike), None);
        }
        let Value::Host(original) = &current else {
            panic!("expected world version")
        };
        for other in [
            Value::Host(HostRef::new(original.kind(), original.key())),
            host_neoforge_loader::world_version("26.2"),
            host_neoforge_loader::mod_info("26.3"),
            Value::Ref(Some("26.3".into())),
            Value::Ref(None),
        ] {
            assert_eq!(host.world_pack_format(&other, &server), None);
        }
        assert_eq!(StdHost::new().world_pack_format(&current, &server), None);
        let other = StdHost::new().with_game_version("26.2");
        assert_eq!(other.world_pack_format(&current, &server), None);
    }

    #[test]
    fn resource_copy_requires_known_absence_and_capacity() {
        let host = StdHost::new()
            .with_resource("horizon/game/config/parent-file", "parent-resource")
            .with_resource_bytes("horizon/game/config/parent-file", b"AB".to_vec());
        let mut session = HostSession::new(NativeJar::default(), host, Arc::new(Routes::default()));
        let mut ctx = session.enter();
        let parent_bytes = ctx.host().resource_stream_peek("parent-resource");
        assert_eq!(parent_bytes.as_deref(), Some(b"AB".as_slice()));
        ctx.mark_file_unknown("/horizon/game/config/unknown");
        ctx.mark_path_unknown("/horizon/game/config/sub/file");
        ctx.mark_path_unknown("/horizon/game/config/child");
        for path in [
            "config",
            "/tmp/config",
            "config/missing/file",
            "config/./file",
            "config/parent-file",
            "config/parent-file/file",
            "config/unknown",
            "config/sub",
            "config/child/file",
        ] {
            assert_eq!(
                ctx.copy_resource_if_missing(path, "QUI=").unwrap(),
                None,
                "{path}"
            );
        }
        assert_eq!(
            ctx.host().resource_stream_peek("parent-resource"),
            parent_bytes
        );
        let target = "config/default.toml";
        let key = "/horizon/game/config/default.toml";
        ctx.runtime
            .io_files
            .insert("full".into(), "x".repeat(MAX_PERSISTENT_IO_BYTES));
        assert_eq!(ctx.copy_resource_if_missing(target, "QUI=").unwrap(), None);
        assert!(!ctx.runtime.io_file_bytes.contains_key(key));
        ctx.runtime.io_files.remove("full");
        assert_eq!(
            ctx.copy_resource_if_missing(target, "AP8=").unwrap(),
            Some(Value::Long(2))
        );
        assert_eq!(ctx.copy_resource_if_missing(key, "QUI=").unwrap(), None);
        assert_eq!(ctx.runtime.io_file_bytes[key], [0, 255]);
        assert_eq!(ctx.file_epoch(), (false, None));
        ctx.mark_path_unknown("/");
        assert_eq!(
            ctx.copy_resource_if_missing("config/other", "QUI=")
                .unwrap(),
            None
        );
        assert_eq!(ctx.file_epoch(), (true, None));
    }

    #[test]
    fn known_absence_in_a_declared_folder_still_obeys_local_marks() {
        let mut host = StdHost::new();
        host.declare_session_folders(&BTreeSet::from(["config/fresh".into()]))
            .unwrap();
        let mut session = HostSession::new(NativeJar::default(), host, Arc::new(Routes::default()));
        let mut ctx = session.enter();
        let path = "/horizon/game/config/fresh/client/default/settings.ini";
        let skipped = MethodRef {
            owner: "demo/Plugin".into(),
            name: "skipped".into(),
            descriptor: "()V".into(),
        };
        ctx.note_counted_call(&skipped, OperandTier::Other);
        assert!(ctx.file_epoch().0);
        assert!(ctx.file_known_absent(path));
        assert!(!ctx.file_known_absent("config/fresh2/client/default/settings.ini"));
        ctx.mark_path_unknown("/horizon/game/config/fresh/client");
        assert!(!ctx.file_known_absent(path));
        assert!(ctx.file_known_absent("config/fresh/other.ini"));
        ctx.mark_path_unknown("/horizon/game/config");
        assert!(!ctx.file_known_absent("config/fresh/other.ini"));
    }

    #[test]
    fn known_absence_waits_for_streams_on_the_same_path() {
        for owner in ["java/io/FileReader", "java/io/FileWriter"] {
            let mut session = held_session();
            let stream = {
                let mut ctx = session.enter();
                let stream = open_stream(&mut ctx, owner, HELD).unwrap();
                // Isolate the stat guard from the separate checks on Java deletes.
                assert_eq!(
                    ctx.runtime.delete_path(HELD),
                    file_attributes::Deletion::Deleted
                );
                assert!(!ctx.file_known_absent("config/held.json"));
                assert!(ctx.file_known_absent("config/sibling.json"));
                stream
            };
            let mut ctx = session.enter();
            assert!(!ctx.file_known_absent(HELD));
            close_stream(&mut ctx, owner, &stream);
            assert!(!ctx.stream_open_on_path(HELD));
            // We bypassed the Java delete guard above. Closing a writer can publish
            // its sink again. A published file must still prevent a missing answer.
            if owner == "java/io/FileWriter" && ctx.runtime.io_files.contains_key(HELD) {
                assert!(!ctx.file_known_absent(HELD));
                assert_eq!(
                    ctx.runtime.delete_path(HELD),
                    file_attributes::Deletion::Deleted
                );
            }
            assert!(ctx.file_known_absent(HELD));
        }
    }

    #[test]
    fn known_absence_keeps_unicode_spelling_and_checks_byte_lengths() {
        let mut session = held_session();
        let mut ctx = session.enter();
        assert!(ctx.file_known_absent("config/é-gone"));
        ctx.mark_path_unknown("/horizon/game/config/é-gone");
        assert!(!ctx.file_known_absent("config/é-gone"));
        assert!(ctx.file_known_absent("config/e\u{301}-gone"));
        let prefix = "é".repeat(127);
        assert!(ctx.file_known_absent(&format!("config/{prefix}x")));
        assert!(!ctx.file_known_absent(&format!("config/{prefix}é")));
        assert!(!ctx.file_known_absent("config/\u{fffd}"));
    }

    #[test]
    fn known_absence_stops_after_an_unconfined_mutation() {
        let mut host = StdHost::new();
        host.declare_session_folders(&BTreeSet::from(["config/fresh".into()]))
            .unwrap();
        let mut session = HostSession::new(NativeJar::default(), host, Arc::new(Routes::default()));
        let mut ctx = session.enter();
        let path = "config/fresh/client/settings.ini";
        assert!(ctx.file_known_absent(path));
        ctx.mark_path_unknown("/");
        assert!(!ctx.file_known_absent(path));
    }

    #[test]
    fn known_absence_needs_a_clean_plain_missing_path() {
        let mut host = StdHost::new()
            .with_resource("horizon/game/config/parent-file", "parent-resource")
            .with_resource_bytes("horizon/game/config/parent-file", b"AB".to_vec());
        host.seed_fabric_config_files(&BTreeMap::from([("held".into(), "x".into())]))
            .unwrap();
        let mut session = HostSession::new(NativeJar::default(), host, Arc::new(Routes::default()));
        let mut ctx = session.enter();
        let parent_bytes = ctx.host().resource_stream_peek("parent-resource");
        assert_eq!(parent_bytes.as_deref(), Some(b"AB".as_slice()));
        ctx.mark_file_unknown("/horizon/game/config/unknown");
        ctx.mark_path_unknown("/horizon/game/config/sub/file");
        ctx.mark_path_unknown("/horizon/game/config/child");
        for path in [
            "config/gone",
            "/horizon/game/config/gone",
            "config/no/such/folder/gone",
        ] {
            assert!(ctx.file_known_absent(path), "{path}");
        }
        for path in [
            "",
            "config",
            "config/held",
            "config/held/file",
            "config/parent-file",
            "config/parent-file/file",
            "config/unknown",
            "config/sub",
            "config/child/file",
            "config/./gone",
            "config/../config/gone",
            "config//gone",
            "./config/gone",
            "mods/gone.jar",
            "/tmp/gone",
        ] {
            assert!(!ctx.file_known_absent(path), "{path}");
        }
        // Asking drained no resource, counted nothing and set no mark.
        assert_eq!(
            ctx.host().resource_stream_peek("parent-resource"),
            parent_bytes
        );
        assert_eq!(ctx.host().unknown_host_call_count(), 0);
        assert_eq!(ctx.file_epoch(), (false, None));
        ctx.mark_path_unknown("/");
        assert!(!ctx.file_known_absent("config/gone"));
        assert_eq!(ctx.file_epoch(), (true, None));
    }

    #[test]
    fn atomic_siblings_require_known_paths_and_a_complete_source() {
        let mut host = StdHost::new()
            .with_resource("horizon/game/config/alias", "resource")
            .with_resource("horizon/game/config/parent-file", "parent-resource")
            .with_resource_bytes("horizon/game/config/parent-file", b"AB".to_vec());
        host.seed_fabric_config_files(&BTreeMap::from([
            ("from".into(), "new".into()),
            ("to".into(), "old".into()),
            ("alias".into(), "shadow".into()),
        ]))
        .unwrap();
        let mut session = HostSession::new(NativeJar::default(), host, Arc::new(Routes::default()));
        let mut ctx = session.enter();
        let source = "config/from";
        let target = "config/to";
        assert!(ctx.can_move_atomic_sibling(source, target));
        assert!(ctx.can_move_atomic_sibling(source, "/horizon/game/config/missing"));
        let parent_bytes = ctx.host().resource_stream_peek("parent-resource");
        assert_eq!(parent_bytes.as_deref(), Some(b"AB".as_slice()));
        for (src, dst) in [
            (source, "/horizon/game/config/from"),
            (source, "config"),
            (source, "other"),
            (source, "config/./to"),
            (source, "config/sub/to"),
            (source, "config/parent-file/child"),
            (source, "/tmp/to"),
            ("config/missing", target),
            ("config/alias", target),
            (source, "config/alias"),
            ("config/../config/from", target),
        ] {
            assert!(!ctx.can_move_atomic_sibling(src, dst), "{src} to {dst}");
        }
        assert_eq!(
            ctx.host().resource_stream_peek("parent-resource"),
            parent_bytes
        );
        let key = "/horizon/game/config/from";
        let bytes = ctx
            .runtime
            .io_file_bytes
            .insert(key.to_owned(), vec![0xff])
            .unwrap();
        assert!(!ctx.can_move_atomic_sibling(source, target));
        ctx.runtime.io_file_bytes.insert(key.to_owned(), bytes);
        ctx.mark_path_unknown("/horizon/game/config/missing/sub");
        assert!(!ctx.can_move_atomic_sibling(source, "config/missing"));
        ctx.mark_file_unknown("/horizon/game/config/to");
        assert!(!ctx.can_move_atomic_sibling(source, target));
        assert!(ctx.can_move_atomic_sibling(source, "config/different"));
        ctx.mark_path_unknown("/horizon/game/config");
        assert!(!ctx.can_move_atomic_sibling(source, "config/different"));
        assert_eq!(ctx.file_epoch(), (false, None));
        assert_eq!(ctx.host().unknown_host_call_count(), 0);
        ctx.mark_path_unknown("/");
        assert!(!ctx.can_move_atomic_sibling(source, target));
        assert_eq!(ctx.file_epoch(), (true, None));
    }

    #[test]
    fn session_config_keeps_only_executed_writes_and_honours_local_marks() {
        let a = "/horizon/game/config/a";
        let b = "/horizon/game/config/b";
        let mut host = StdHost::new();
        host.seed_fabric_files(
            &std::collections::BTreeMap::from([
                ("a".into(), "x".into()),
                ("b".into(), "y".into()),
                ("sibling".into(), "z".into()),
            ]),
            &std::collections::BTreeSet::from(["a".into(), "b".into()]),
        )
        .unwrap();
        let open = |host| HostSession::new(NativeJar::default(), host, Arc::new(Routes::default()));
        let mut session = open(host);
        let call = MethodRef {
            owner: "demo/Plugin".into(),
            name: "skipped".into(),
            descriptor: "()V".into(),
        };
        {
            let mut ctx = session.enter();
            ctx.note_counted_call(&call, OperandTier::Other);
            assert_eq!(
                ctx.file_epoch(),
                (true, Some(&(call.clone(), OperandTier::Other)))
            );
            for path in [
                "/",
                "/horizon/game/config",
                "/horizon/game/config/sibling",
                "/horizon/game/config/a/x",
            ] {
                assert!(ctx.runtime.io_file_unknown(path), "{path}");
            }
            assert!(!ctx.runtime.io_file_unknown(a));
            assert!(!ctx.runtime.io_file_unknown(b));
            ctx.taint_session_files(&[a.into()]);
            assert!(ctx.runtime.io_file_unknown(a));
            assert!(!ctx.runtime.io_file_unknown(b));
        }
        let host = session.finish().unwrap();
        assert!(host.io_file_unknown(a));
        assert!(!host.io_file_unknown("config/b"));
        assert!(host.io_file_unknown("config/sibling"));
        for path in ["/", "/horizon/game/config", b] {
            let mut session = open(host.clone());
            let mut ctx = session.enter();
            ctx.mark_path_unknown(path);
            assert!(ctx.runtime.io_file_unknown(b), "{path}");
        }
    }

    /// A declared absent folder answers a filtered listing after the epoch, for its own subtree
    /// only, and no longer once a counted change may have reached it.
    #[test]
    fn a_session_folder_answers_until_a_counted_change_may_reach_it() {
        const F: &str = "/horizon/game/packs";
        let mut host = StdHost::new();
        host.declare_session_folders(&BTreeSet::from(["packs".into()]))
            .unwrap();
        assert_eq!(host.unknown_host_call_count(), 1, "one count per launch");
        assert!(!host.io_is_directory(F), "declaring one makes nothing");
        let open = |host| HostSession::new(NativeJar::default(), host, Arc::new(Routes::default()));
        let method = |owner: &str, name: &str| MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: "()V".into(),
        };
        let skipped = method("demo/Plugin", "skipped");
        // `null` for a missing folder. `None` when the model counted the call.
        let list = |session: &mut HostSession, path: &str| {
            session
                .with_host_io(|host| {
                    let jar = NativeJar::default();
                    let before = host.unknown_host_call_count();
                    let path = Value::Host(HostRef::new(HostKind::Path, path));
                    let (owner, to_file) = ("java/nio/file/Path", "()Ljava/io/File;");
                    let file = jar
                        .invoke_virtual_with_args(owner, "toFile", to_file, path, &[], host)
                        .unwrap();
                    let value = jar.invoke_virtual_with_args(
                        "java/io/File",
                        "listFiles",
                        "(Ljava/io/FileFilter;)[Ljava/io/File;",
                        file,
                        &[Value::Ref(Some("filter".into()))],
                        host,
                    );
                    (host.unknown_host_call_count() == before).then(|| value.unwrap())
                })
                .unwrap()
        };
        let mut session = open(host.clone());
        session
            .enter()
            .note_counted_call(&skipped, OperandTier::Other);
        assert_eq!(list(&mut session, F), Some(Value::Ref(None)));
        for other in ["packs2", "Packs", "other", "config/packs"] {
            let other = format!("/horizon/game/{other}");
            assert_eq!(list(&mut session, &other), None, "{other}");
        }
        {
            let ctx = session.enter();
            assert!(ctx.file_epoch().0, "the epoch itself stays");
            assert!(ctx.runtime.io_file_unknown("/horizon/game"));
            assert!(!ctx.runtime.io_file_unknown("/horizon/game/packs/a/b"));
        }
        // The same launch without the declaration.
        let mut strict = open(StdHost::new());
        strict
            .enter()
            .note_counted_call(&skipped, OperandTier::Other);
        assert_eq!(list(&mut strict, F), None);

        let files = "java/nio/file/Files";
        for (name, paths, known) in [
            ("move", &["config/a", "config/b"][..], true),
            ("move", &["config/a", "packs/b"][..], false),
            ("delete", &["packs"][..], false),
            ("delete", &["/horizon/game"][..], false),
            ("write", &[][..], false),
            ("createDirectories", &["config/a"][..], true),
            ("createDirectories", &["/horizon/game"][..], true),
            ("createDirectories", &["packs/a"][..], false),
            ("createTempFile", &["config"][..], true),
            ("createTempFile", &["/horizon/game"][..], false),
            ("createTempFile", &["packs/a"][..], false),
        ] {
            let mut session = open(host.clone());
            {
                let mut ctx = session.enter();
                let paths: Vec<String> = paths.iter().map(|p| p.to_string()).collect();
                ctx.counted_file_paths(&method(files, name), &paths);
                ctx.note_counted_call(&method(files, name), OperandTier::Other);
                let shown: Vec<_> = ctx.session_folder_snapshot().collect();
                assert_eq!(shown, [(F, known.then_some(None))], "{name} {paths:?}");
            }
            let expect = known.then_some(Value::Ref(None));
            assert_eq!(list(&mut session, F), expect, "{name} {paths:?}");
        }
        for mark in ["/", "/horizon/game", F, "/horizon/game/packs/a"] {
            let mut session = open(host.clone());
            session.enter().mark_path_unknown(mark);
            assert_eq!(list(&mut session, F), None, "{mark}");
        }
    }

    /// One folder below `config` has the same contract. `config` and its other children get none.
    #[test]
    fn a_session_folder_below_config_leaves_config_as_it_was() {
        const F: &str = "/horizon/game/config/voicechat";
        let mut host = StdHost::new();
        host.declare_session_folders(&BTreeSet::from(["config/voicechat".into()]))
            .unwrap();
        assert_eq!(host.unknown_host_call_count(), 1, "one count per launch");
        assert!(!host.io_is_directory(F), "declaring one makes nothing");
        let open = |host| HostSession::new(NativeJar::default(), host, Arc::new(Routes::default()));
        let method = |owner: &str, name: &str| MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: "()V".into(),
        };
        let skipped = method("demo/Plugin", "skipped");
        {
            let mut session = open(host.clone());
            let mut ctx = session.enter();
            ctx.note_counted_call(&skipped, OperandTier::Other);
            assert!(ctx.file_epoch().0, "the epoch itself stays");
            for path in [
                "/horizon/game",
                "/horizon/game/config",
                "/horizon/game/config/a",
                "/horizon/game/config/voicechat2",
                "/horizon/game/config/Voicechat",
                "/horizon/game/voicechat",
                "/etc/voicechat",
            ] {
                assert!(ctx.runtime.io_file_unknown(path), "{path}");
            }
            assert!(!ctx.runtime.io_file_unknown(F));
            assert!(!ctx.runtime.io_file_unknown(&format!("{F}/a/b")));
            ctx.runtime
                .io_files
                .insert(format!("{F}/a.properties"), "x".into());
            let shown: Vec<_> = ctx.session_folder_snapshot().collect();
            assert_eq!(shown, [(F, Some(Some(1)))], "an executed write is kept");
        }
        // The same launch without the declaration.
        let mut strict = open(StdHost::new());
        let mut ctx = strict.enter();
        ctx.note_counted_call(&skipped, OperandTier::Other);
        assert!(ctx.runtime.io_file_unknown(F));

        for (name, paths, known) in [
            ("move", &["config/a", "config/b"][..], true),
            ("move", &["config/a", "config/voicechat/b"][..], false),
            ("delete", &["config/voicechat"][..], false),
            ("delete", &["config"][..], false),
            ("write", &[][..], false),
            ("createDirectories", &["config"][..], true),
            ("createDirectories", &["config/voicechat"][..], false),
            ("createTempFile", &["/horizon/game"][..], true),
            ("createTempFile", &["config"][..], false),
        ] {
            let mut session = open(host.clone());
            let mut ctx = session.enter();
            let paths: Vec<String> = paths.iter().map(|p| p.to_string()).collect();
            ctx.counted_file_paths(&method("java/nio/file/Files", name), &paths);
            ctx.note_counted_call(&method("java/nio/file/Files", name), OperandTier::Other);
            let shown: Vec<_> = ctx.session_folder_snapshot().collect();
            assert_eq!(shown, [(F, known.then_some(None))], "{name} {paths:?}");
        }
        for mark in ["/", "/horizon/game/config", F] {
            let mut session = open(host.clone());
            let mut ctx = session.enter();
            ctx.mark_path_unknown(mark);
            assert!(ctx.runtime.io_file_unknown(F), "{mark}");
        }
    }

    /// The embedder names the open world's folder while the session is open, and the session
    /// must follow it from then on, through its own stores too.
    #[test]
    fn a_withheld_folder_reaches_an_open_session_and_outlives_it() {
        const WORLD: &str = "/horizon/game/saves/B5";
        let inside = [WORLD, "/horizon/game/saves/B5/serverconfig/a.toml"];
        let outside = [
            "/horizon/game/saves",
            "/horizon/game/saves/B52",
            "/horizon/game/config/a.toml",
        ];
        let mut session = HostSession::new(
            NativeJar::default(),
            StdHost::new(),
            Arc::new(Routes::default()),
        );
        for path in inside {
            assert!(!session.enter().file_unknown(path), "{path}");
        }
        session.host_mut().withhold_folder(WORLD);
        for stored in [false, true] {
            if stored {
                session.collection_point().unwrap();
                session.with_host_io(|_| ()).unwrap();
            }
            let ctx = session.enter();
            for path in inside {
                assert!(ctx.file_unknown(path), "{path} {stored}");
            }
            for path in outside {
                assert!(!ctx.file_unknown(path), "{path} {stored}");
            }
            for above in ["/", "/horizon/game", "/horizon/game/saves"] {
                assert!(ctx.runtime.io_unknown_below(above), "{above}");
            }
            assert!(!ctx.runtime.io_unknown_below("/horizon/game/config"));
            assert!(ctx.runtime.io_any_file_unknown());
            assert!(!ctx.file_epoch().0);
        }
        let host = session.finish().unwrap();
        for path in inside {
            assert!(host.io_file_unknown(path), "{path}");
        }
        for path in outside {
            assert!(!host.io_file_unknown(path), "{path}");
        }
    }

    /// What the launch declared strictly below a withheld folder stays known. A declaration of
    /// the folder itself does not say what the game put there since.
    #[test]
    fn a_withheld_folder_keeps_what_the_launch_declared_below_it() {
        let mut host = StdHost::new();
        host.seed_fabric_files(
            &BTreeMap::from([("own.toml".into(), "a=1".into())]),
            &BTreeSet::from(["own.toml".into()]),
        )
        .unwrap();
        host.declare_session_folders(&BTreeSet::from(["config/packs".into(), "world".into()]))
            .unwrap();
        host.withhold_folder("/horizon/game/config");
        host.withhold_folder("/horizon/game/world");
        for (path, unknown) in [
            ("/horizon/game/config/own.toml", false),
            ("/horizon/game/config/packs/a.zip", false),
            ("/horizon/game/config/other.toml", true),
            ("/horizon/game/config/packs2", true),
            ("/horizon/game/world", true),
            ("/horizon/game/world/level.dat", true),
        ] {
            assert_eq!(host.io_file_unknown(path), unknown, "{path}");
        }
        let mut session = HostSession::new(NativeJar::default(), host, Arc::new(Routes::default()));
        let ctx = session.enter();
        assert!(ctx.session_path_known("/horizon/game/config/own.toml"));
        assert!(!ctx.session_path_known("/horizon/game/world/level.dat"));
    }

    /// Executed writes are kept, and entries still follow the ordinary listing rules: the
    /// filter is the mod's code, so a listing it decides is counted.
    #[test]
    fn a_session_folder_keeps_executed_writes() {
        const F: &str = "/horizon/game/packs";
        let mut host = StdHost::new();
        host.declare_session_folders(&BTreeSet::from(["packs".into()]))
            .unwrap();
        let mut session = HostSession::new(NativeJar::default(), host, Arc::new(Routes::default()));
        let mut ctx = session.enter();
        let skipped = MethodRef {
            owner: "demo/Plugin".into(),
            name: "skipped".into(),
            descriptor: "()V".into(),
        };
        ctx.note_counted_call(&skipped, OperandTier::Other);
        ctx.runtime.io_dirs.insert(F.into());
        let shown = |ctx: &HostContext<'_, '_>| {
            let (path, state) = ctx.session_folder_snapshot().next().unwrap();
            assert_eq!(path, F);
            state
        };
        assert_eq!(shown(&ctx), Some(Some(0)));
        ctx.runtime
            .io_files
            .insert(format!("{F}/a.zip"), "x".into());
        assert_eq!(shown(&ctx), Some(Some(1)));
        ctx.mark_file_unknown("packs/a.zip");
        assert_eq!(shown(&ctx), None);
    }

    #[test]
    fn session_folders_are_free_names_with_at_most_config_above() {
        let declare = |host: &mut StdHost, name: &str| {
            host.declare_session_folders(&BTreeSet::from(["ok".into(), name.into()]))
        };
        for bad in [
            "",
            ".",
            "..",
            "a/b",
            "/a",
            "a b",
            "config",
            "mods",
            "config/",
            "config/..",
            "config/a/b",
            "mods/a",
        ] {
            let mut host = StdHost::new();
            assert!(declare(&mut host, bad).is_err(), "{bad}");
            assert!(host.session_folders.is_empty(), "no partial declaration");
            assert_eq!(host.unknown_host_call_count(), 0);
        }
        for mark in ["/horizon/game/packs", "/horizon/game/packs/a"] {
            let mut host = StdHost::new();
            host.mark_presented_paths_unknown([mark]);
            assert!(declare(&mut host, "packs").is_err(), "{mark}");
        }
        for mark in [
            "/horizon/game/config",
            "/horizon/game/config/a",
            "/horizon/game/config/a/b",
        ] {
            let mut host = StdHost::new();
            host.mark_presented_paths_unknown([mark]);
            assert!(declare(&mut host, "config/a").is_err(), "{mark}");
        }
        for file in ["a", "a/b"] {
            let mut host = StdHost::new();
            host.seed_fabric_config_files(&BTreeMap::from([(file.into(), "x".into())]))
                .unwrap();
            assert!(
                declare(&mut host, "config/a").is_err(),
                "occupied by {file}"
            );
        }
        let mut host = StdHost::new();
        host.declare_session_folders(&BTreeSet::new()).unwrap();
        assert_eq!(
            host.unknown_host_call_count(),
            0,
            "nothing asked, nothing counted"
        );
    }

    const DOT_FOLDER: &str = "/horizon/game/./config/voice";
    const DOT_FILE: &str = "/horizon/game/./config/flat.properties";

    /// A declared file `config/flat.properties`, an undeclared `config/plain.properties`, and
    /// the absent session folder `config/voice`. The folder is inserted directly, because the
    /// launch option takes only names directly in the game folder.
    fn dot_session() -> HostSession {
        let mut host = StdHost::new();
        host.seed_fabric_files(
            &BTreeMap::from([
                ("flat.properties".into(), "old".into()),
                ("plain.properties".into(), "old".into()),
            ]),
            &BTreeSet::from(["flat.properties".into()]),
        )
        .unwrap();
        host.session_folders
            .insert("/horizon/game/config/voice".into());
        HostSession::new(NativeJar::default(), host, Arc::new(Routes::default()))
    }

    const EXISTS: (&str, &str) = (
        "exists",
        "(Ljava/nio/file/Path;[Ljava/nio/file/LinkOption;)Z",
    );
    const CREATE_DIRECTORIES: (&str, &str) = (
        "createDirectories",
        "(Ljava/nio/file/Path;[Ljava/nio/file/attribute/FileAttribute;)Ljava/nio/file/Path;",
    );

    /// A `Files` call as the sandbox makes it, its options an empty array. `None`: counted.
    fn dot_call(
        session: &mut HostSession,
        (name, descriptor): (&str, &str),
        path: &str,
    ) -> Option<Value> {
        let args: Vec<Value> = crate::runtime::jdk_string_builder::parameters(descriptor)
            .into_iter()
            .map(|param| {
                if param.starts_with('[') {
                    Value::Host(HostRef::new(
                        HostKind::UnknownArray,
                        format!("{param}#empty"),
                    ))
                } else {
                    Value::Host(HostRef::new(HostKind::Path, path))
                }
            })
            .collect();
        session
            .with_host_io(|host| {
                let before = host.unknown_host_call_count();
                let value = NativeJar::default().invoke_static_site_with_args(
                    "java/nio/file/Files",
                    name,
                    descriptor,
                    &args,
                    host,
                );
                (host.unknown_host_call_count() == before).then(|| value.unwrap())
            })
            .unwrap()
    }

    /// `Files.newOutputStream` as the sandbox opens it: the verdict, then the member.
    fn dot_open(ctx: &mut HostContext<'_, '_>, path: &str, options: &[&str]) -> Option<Value> {
        let open = io_member(
            "java/nio/file/Files",
            "newOutputStream",
            "(Ljava/nio/file/Path;[Ljava/nio/file/OpenOption;)Ljava/io/OutputStream;",
        );
        let options = options
            .iter()
            .map(|name| {
                Value::Ref(Some(format!(
                    "enum/java/nio/file/StandardOpenOption/{name}"
                )))
            })
            .collect();
        let options = ctx.array("[Ljava/nio/file/OpenOption;", options).unwrap();
        let args = [Value::Host(HostRef::new(HostKind::Path, path)), options];
        if ctx.stream_verdict(false, &open, None, &args) != StreamVerdict::Answer {
            return None;
        }
        let before = ctx.host().unknown_host_call_count();
        let stream = ctx.call_member(Access::Static, open, None, &args).unwrap();
        assert_eq!(ctx.host().unknown_host_call_count(), before, "{path}");
        ctx.retain(&stream);
        Some(stream)
    }

    const SAVE: &[&str] = &["CREATE", "SYNC", "TRUNCATE_EXISTING"];

    /// Simple Voice Chat's save after the epoch: `/horizon/game/./config/...` reaches the
    /// session's own folder, the returned path keeps its `.`, and every row is keyed without it.
    #[test]
    fn a_session_path_with_the_game_folders_dot_saves_and_keeps_its_spelling() {
        let mut session = dot_session();
        session.enter().note_counted_call(
            &io_member("demo/Plugin", "skipped", "()V"),
            OperandTier::Other,
        );
        let file = format!("{DOT_FOLDER}/voicechat-server.properties");
        for path in [DOT_FOLDER, file.as_str()] {
            let answer = dot_call(&mut session, EXISTS, path);
            assert_eq!(answer, Some(Value::Int(0)), "{path}");
        }
        // No parent yet: the JDK throws with the path's text.
        assert_eq!(dot_open(&mut session.enter(), &file, SAVE), None);
        for _ in 0..2 {
            let made = dot_call(&mut session, CREATE_DIRECTORIES, DOT_FOLDER).unwrap();
            assert_eq!(host_path::path_key(&made), Some(DOT_FOLDER));
            assert_ne!(made, host_path::path_value("/horizon/game/config/voice"));
        }
        for path in [DOT_FOLDER, "/horizon/game/config/voice"] {
            let answer = dot_call(&mut session, EXISTS, path);
            assert_eq!(answer, Some(Value::Int(1)), "{path}");
        }
        let saves: [(&str, &[&str]); 3] = [(&file, SAVE), (&file, &[]), (DOT_FILE, SAVE)];
        for (path, options) in saves {
            let mut ctx = session.enter();
            let stream = dot_open(&mut ctx, path, options).unwrap();
            let plain = path.replace("/./", "/");
            assert!(ctx.stream_open_on_path(&plain), "one key, both spellings");
            assert_eq!(dot_open(&mut ctx, path, options), None, "a second writer");
            let write = io_member("java/io/OutputStream", "write", "([BII)V");
            let bytes = b"a=b\n".map(|byte| Value::Int(byte.into())).to_vec();
            let bytes = ctx.array("[B", bytes).unwrap();
            let args = [bytes, Value::Int(0), Value::Int(4)];
            ctx.call_member(Access::Virtual, write, Some(&stream), &args)
                .unwrap();
            close_stream(&mut ctx, "java/io/OutputStream", &stream);
            assert_eq!(ctx.runtime.io_file_bytes[&plain], b"a=b\n");
            assert!(!ctx.runtime.io_file_unknown(&plain));
        }
        let ctx = session.enter();
        let rt = &*ctx.runtime;
        let mut keys = rt
            .io_files
            .keys()
            .chain(rt.io_file_bytes.keys())
            .chain(rt.io_dirs.iter());
        assert!(keys.all(|path| !path.contains("/./")));
        assert!(ctx.file_epoch().0, "the epoch itself stays");
    }

    /// Everything but the one spelling of an owned path stays counted. No epoch here, so the
    /// path rule alone decides.
    #[test]
    fn an_inner_dot_outside_the_session_spelling_is_counted() {
        for path in [
            "/horizon/game/./config",
            "/horizon/game/./config/",
            "/horizon/game/./config/other",
            "/horizon/game/./config/voice2",
            "/horizon/game/./config/plain.properties",
            "/horizon/game/./mods/voice",
            "/horizon/game/././config/voice",
            "/horizon/game/./config/./voice",
            "/horizon/game/./config/voice/.",
            "/horizon/game/./config/voice/./a",
            "/horizon/game/./config/voice//a",
            "/horizon/game/./config/../config/voice",
            "/horizon/game/./config/voice/../voice",
            "/horizon/game/./config/voice/..",
            "/horizon/game/./config//voice",
            "/horizon/game/../game/config/voice",
            "/horizon/game/config/./voice",
            "/horizon/./game/config/voice",
            "/./horizon/game/config/voice",
            "config/./voice",
            "/tmp/./config/voice",
            "/home/game/./config/voice",
        ] {
            for call in [EXISTS, CREATE_DIRECTORIES] {
                let answer = dot_call(&mut dot_session(), call, path);
                assert_eq!(answer, None, "{call:?} {path}");
            }
            let mut session = dot_session();
            let opened = dot_open(&mut session.enter(), path, SAVE);
            assert_eq!(opened, None, "{path}");
        }
        // The other members keep counting it, on a file that exists.
        for call in [
            (
                "isDirectory",
                "(Ljava/nio/file/Path;[Ljava/nio/file/LinkOption;)Z",
            ),
            ("readString", "(Ljava/nio/file/Path;)Ljava/lang/String;"),
            ("deleteIfExists", "(Ljava/nio/file/Path;)Z"),
            (
                "createDirectory",
                "(Ljava/nio/file/Path;[Ljava/nio/file/attribute/FileAttribute;)Ljava/nio/file/Path;",
            ),
            (
                "newInputStream",
                "(Ljava/nio/file/Path;[Ljava/nio/file/OpenOption;)Ljava/io/InputStream;",
            ),
        ] {
            let answer = dot_call(&mut dot_session(), call, DOT_FILE);
            assert_eq!(answer, None, "{call:?}");
        }
        let refused: [&[&str]; 4] = [
            &["CREATE"],
            &["READ"],
            &["CREATE", "APPEND"],
            &["CREATE_NEW", "WRITE"],
        ];
        for options in refused {
            let mut session = dot_session();
            let opened = dot_open(&mut session.enter(), DOT_FILE, options);
            assert_eq!(opened, None, "{options:?}");
        }
    }

    /// Without the declaration, after a mark, over a regular file, or past PATH_MAX as written,
    /// the spelling is counted as before.
    #[test]
    fn a_session_dot_path_needs_a_known_owned_target() {
        let path = format!("{DOT_FOLDER}/a");
        for mark in [
            "/",
            "/horizon/game",
            "/horizon/game/config",
            "/horizon/game/config/voice",
            "/horizon/game/config/voice/a",
        ] {
            for call in [EXISTS, CREATE_DIRECTORIES] {
                let mut session = dot_session();
                session.enter().mark_path_unknown(mark);
                let answer = dot_call(&mut session, call, &path);
                assert_eq!(answer, None, "{call:?} {mark}");
            }
        }
        let mut session = dot_session();
        session
            .enter()
            .mark_file_unknown("/horizon/game/config/flat.properties");
        assert_eq!(dot_call(&mut session, EXISTS, DOT_FILE), None);
        assert_eq!(dot_open(&mut session.enter(), DOT_FILE, SAVE), None);

        let routes = Arc::new(Routes::default());
        let mut undeclared = HostSession::new(NativeJar::default(), StdHost::new(), routes);
        assert_eq!(dot_call(&mut undeclared, EXISTS, DOT_FOLDER), None);

        // `createDirectories` on a regular file throws with the path's text.
        let answer = dot_call(&mut dot_session(), CREATE_DIRECTORIES, DOT_FILE);
        assert_eq!(answer, None);

        // The kernel measures the text it is given: 4095 bytes pass and 4096 do not, although
        // the plain form of both fits.
        for (length, expected) in [(4095, Some(Value::Int(0))), (4096, None)] {
            let mut path = DOT_FOLDER.to_owned();
            while length - path.len() > 200 {
                path.push('/');
                path.push_str(&"d".repeat(99));
            }
            path.push('/');
            path.push_str(&"e".repeat(length - path.len()));
            assert_eq!(path.len(), length);
            let answer = dot_call(&mut dot_session(), EXISTS, &path);
            assert_eq!(answer, expected, "{length}");
        }
    }

    const HELD: &str = "/horizon/game/config/held.json";

    /// A session with `held.json` declared and `plain.json` only supplied.
    fn held_session() -> HostSession {
        let mut host = StdHost::new();
        host.seed_fabric_files(
            &BTreeMap::from([
                ("held.json".into(), "abc".into()),
                ("plain.json".into(), "abc".into()),
            ]),
            &BTreeSet::from(["held.json".into()]),
        )
        .unwrap();
        HostSession::new(NativeJar::default(), host, Arc::new(Routes::default()))
    }

    fn io_member(owner: &str, name: &str, descriptor: &str) -> MethodRef {
        MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        }
    }

    /// Open `path` as the sandbox does: the verdict, then the member. `None`: it is counted.
    fn open_stream(ctx: &mut HostContext<'_, '_>, owner: &str, path: &str) -> Option<Value> {
        let open = io_member(owner, "<init>", "(Ljava/lang/String;)V");
        let args = [Value::Ref(Some(path.into()))];
        if ctx.stream_verdict(true, &open, None, &args) != StreamVerdict::Answer {
            return None;
        }
        let before = ctx.host().unknown_host_call_count();
        let stream = ctx.allocate(owner).unwrap();
        ctx.retain(&stream);
        ctx.call_member(Access::Constructor, open, Some(&stream), &args)
            .unwrap();
        assert_eq!(ctx.host().unknown_host_call_count(), before, "{owner}");
        Some(stream)
    }

    fn open_text(ctx: &mut HostContext<'_, '_>) -> Option<Value> {
        open_stream(ctx, "java/io/FileReader", HELD)
    }

    /// One `FileReader.read()`; `None` when it is counted.
    fn read_text(ctx: &mut HostContext<'_, '_>, stream: &Value) -> Option<Value> {
        let read = io_member("java/io/FileReader", "read", "()I");
        let key = expect_ref(stream).unwrap().clone();
        if ctx.stream_verdict(false, &read, Some(&key), &[]) != StreamVerdict::Answer {
            return None;
        }
        Some(
            ctx.call_member(Access::Virtual, read, Some(stream), &[])
                .unwrap(),
        )
    }

    fn close_stream(ctx: &mut HostContext<'_, '_>, owner: &str, stream: &Value) {
        let close = io_member(owner, "close", "()V");
        ctx.call_member(Access::Virtual, close, Some(stream), &[])
            .unwrap();
    }

    #[test]
    fn text_readers_share_a_declared_file_with_their_own_positions() {
        let mut session = held_session();
        let first;
        {
            let mut ctx = session.enter();
            let before = ctx.host().unknown_host_call_count();
            first = open_text(&mut ctx).unwrap();
            assert_eq!(read_text(&mut ctx, &first), Some(Value::Int(97)));
            assert!(ctx.only_text_readers_open_on_path("config/held.json"));
            let second = open_text(&mut ctx).unwrap();
            assert_eq!(read_text(&mut ctx, &second), Some(Value::Int(97)));
            assert_eq!(read_text(&mut ctx, &first), Some(Value::Int(98)));
            assert_eq!(read_text(&mut ctx, &second), Some(Value::Int(98)));
            close_stream(&mut ctx, "java/io/FileReader", &second);
            // Closing one leaves the other open, readable and holding the file.
            assert!(ctx.stream_open_on_path(HELD));
            assert_eq!(read_text(&mut ctx, &second), None);
            assert_eq!(read_text(&mut ctx, &first), Some(Value::Int(99)));
            assert_eq!(read_text(&mut ctx, &first), Some(Value::Int(-1)));
            assert_eq!(ctx.host().unknown_host_call_count(), before);
        }
        // The rows and positions outlive a collection point.
        session.collection_point().unwrap();
        let mut ctx = session.enter();
        let third = open_text(&mut ctx).unwrap();
        assert_eq!(read_text(&mut ctx, &third), Some(Value::Int(97)));
        assert_eq!(read_text(&mut ctx, &first), Some(Value::Int(-1)));
        close_stream(&mut ctx, "java/io/FileReader", &first);
        assert!(ctx.stream_open_on_path(HELD));
        close_stream(&mut ctx, "java/io/FileReader", &third);
        assert!(!ctx.stream_open_on_path(HELD));
    }

    /// A reader Java collected unclosed is not closed: the file stays held, by text readers
    /// only, so the answer does not depend on when the collector ran.
    #[test]
    fn a_global_epoch_keeps_an_independently_owned_copy() {
        let mut session = held_session();
        let mut ctx = session.enter();
        let first = open_text(&mut ctx).unwrap();
        assert_eq!(read_text(&mut ctx, &first), Some(Value::Int(97)));
        ctx.note_counted_call(
            &io_member("demo/Plugin", "skipped", "()V"),
            OperandTier::Other,
        );
        assert!(ctx.runtime.io_file_unknown("/"));
        assert!(!ctx.runtime.io_file_unknown(HELD));
        assert!(ctx.only_text_readers_open_on_path(HELD));
        let second = open_text(&mut ctx).unwrap();
        assert_eq!(read_text(&mut ctx, &first), Some(Value::Int(98)));
        assert_eq!(read_text(&mut ctx, &second), Some(Value::Int(97)));
        ctx.mark_file_unknown(HELD);
        assert!(!ctx.only_text_readers_open_on_path(HELD));
        assert!(open_text(&mut ctx).is_none());
    }

    #[test]
    fn a_collected_text_reader_still_holds_and_still_shares() {
        let mut session = held_session();
        let mut ctx = session.enter();
        for _ in 0..2 {
            let leaked = open_text(&mut ctx).unwrap();
            ctx.forget_stream(&leaked);
            assert!(ctx.stream_open_on_path(HELD));
            assert!(ctx.only_text_readers_open_on_path(HELD));
        }
        assert_eq!(open_stream(&mut ctx, "java/io/FileInputStream", HELD), None);
        // A write-open retires the lot. The readers after it see the new bytes.
        let live = open_text(&mut ctx).unwrap();
        let output = open_stream(&mut ctx, "java/io/FileOutputStream", HELD).unwrap();
        assert_eq!(read_text(&mut ctx, &live), None);
        assert_eq!(open_text(&mut ctx), None, "a writer holds the file");
        let write = io_member("java/io/FileOutputStream", "write", "(I)V");
        ctx.call_member(Access::Virtual, write, Some(&output), &[Value::Int(122)])
            .unwrap();
        close_stream(&mut ctx, "java/io/FileOutputStream", &output);
        for _ in 0..2 {
            let fresh = open_text(&mut ctx).unwrap();
            assert_eq!(read_text(&mut ctx, &fresh), Some(Value::Int(122)));
        }
        assert_eq!(read_text(&mut ctx, &live), None);
    }

    /// One text call on a `FileWriter`. `false` when it is counted, with its file unknown.
    fn write_text(ctx: &mut HostContext<'_, '_>, stream: &Value, text: Option<&str>) -> bool {
        let (call, args) = match text {
            Some(text) => (
                io_member("java/io/FileWriter", "write", "(Ljava/lang/String;)V"),
                vec![Value::Ref(Some(text.into()))],
            ),
            None => (io_member("java/io/FileWriter", "flush", "()V"), Vec::new()),
        };
        let key = expect_ref(stream).unwrap().clone();
        match ctx.stream_verdict(false, &call, Some(&key), &args) {
            StreamVerdict::Answer => {
                ctx.call_member(Access::Virtual, call, Some(stream), &args)
                    .unwrap();
                true
            }
            StreamVerdict::Count { writes, .. } => {
                assert_eq!(writes.as_deref(), Some(HELD));
                false
            }
        }
    }

    /// Night Config's two leaks: the writer that makes the empty file, and the one that saves and
    /// only flushes. Neither holds text back, so the next save opens and the file stays known,
    /// whether or not Java collected the writer in between.
    #[test]
    fn an_idle_writer_left_open_is_no_more_than_a_descriptor() {
        for (saved, collected) in [(false, false), (false, true), (true, false), (true, true)] {
            let mut session = held_session();
            let mut ctx = session.enter();
            let old = open_stream(&mut ctx, "java/io/FileWriter", HELD).unwrap();
            if saved {
                assert!(
                    write_text(&mut ctx, &old, Some("one")) && write_text(&mut ctx, &old, None)
                );
            }
            if collected {
                ctx.forget_stream(&old);
            }
            // Held, as by a reader: only a write goes ahead.
            assert!(ctx.stream_open_on_path(HELD) && !ctx.file_unknown(HELD));
            assert_eq!(open_text(&mut ctx), None);
            let new = open_stream(&mut ctx, "java/io/FileWriter", HELD).unwrap();
            assert!(write_text(&mut ctx, &new, Some("two")));
            if !collected {
                // It wrote nothing, and does not publish what the new writer still holds back.
                close_stream(&mut ctx, "java/io/FileWriter", &old);
                ctx.forget_stream(&old);
            }
            assert_eq!(ctx.runtime.io_files[HELD], "");
            assert!(write_text(&mut ctx, &new, None));
            assert_eq!(ctx.runtime.io_files[HELD], "two");
            close_stream(&mut ctx, "java/io/FileWriter", &new);
            assert!(!ctx.stream_open_on_path(HELD) && !ctx.file_unknown(HELD));
            assert_eq!(
                ctx.files_below("/horizon/game")[HELD].as_deref(),
                Some(&b"two"[..])
            );
            assert_eq!(read_text_once(&mut ctx), Some(Value::Int(116)));
        }
    }

    fn read_text_once(ctx: &mut HostContext<'_, '_>) -> Option<Value> {
        let reader = open_text(ctx)?;
        read_text(ctx, &reader)
    }

    /// The old writer's own position is not followed once another write replaced the file, and
    /// text it holds back is lost or not by buffer sizes the model does not have.
    #[test]
    fn a_writer_with_text_or_a_later_write_is_still_counted() {
        let mut session = held_session();
        let mut ctx = session.enter();
        let old = open_stream(&mut ctx, "java/io/FileWriter", HELD).unwrap();
        assert!(ctx.whole_file_write_over_readers(HELD));
        assert!(!write_text(&mut ctx, &old, Some("late")));
        assert!(!write_text(&mut ctx, &old, None));

        for collected in [false, true] {
            let mut session = held_session();
            let mut ctx = session.enter();
            let old = open_stream(&mut ctx, "java/io/FileWriter", HELD).unwrap();
            assert!(write_text(&mut ctx, &old, None) && write_text(&mut ctx, &old, Some("one")));
            if collected {
                ctx.forget_stream(&old);
                assert!(ctx.file_unknown(HELD));
            }
            assert!(!ctx.whole_file_write_over_readers(HELD));
            assert_eq!(open_stream(&mut ctx, "java/io/FileWriter", HELD), None);
        }
    }

    /// A byte reader left open beside a text reader ends the exception, in either order.
    #[test]
    fn a_collected_byte_reader_ends_the_text_exception() {
        for text_first in [true, false] {
            let mut session = held_session();
            let mut ctx = session.enter();
            let bytes = open_stream(&mut ctx, "java/io/FileInputStream", HELD).unwrap();
            assert!(!ctx.only_text_readers_open_on_path(HELD));
            // Two readers of unlike kinds are never open together through the verdict, so the
            // text one is made directly.
            let text = ctx.allocate("java/io/FileReader").unwrap();
            ctx.retain(&text);
            let open = io_member("java/io/FileReader", "<init>", "(Ljava/lang/String;)V");
            let key = expect_ref(&text).unwrap().clone();
            ctx.runtime
                .io_open_reader(&open, &key, HELD, true, None)
                .unwrap();
            let order = if text_first {
                [&text, &bytes]
            } else {
                [&bytes, &text]
            };
            for stream in order {
                ctx.forget_stream(stream);
            }
            assert!(ctx.stream_open_on_path(HELD));
            assert!(!ctx.only_text_readers_open_on_path(HELD));
            assert_eq!(open_text(&mut ctx), None, "text first: {text_first}");
        }
    }

    #[test]
    fn every_other_open_file_keeps_its_one_stream() {
        // Only supplied, not declared.
        let plain = "/horizon/game/config/plain.json";
        let mut session = held_session();
        let mut ctx = session.enter();
        open_stream(&mut ctx, "java/io/FileReader", plain).unwrap();
        assert!(!ctx.only_text_readers_open_on_path(plain));
        assert_eq!(open_stream(&mut ctx, "java/io/FileReader", plain), None);

        // Another kind of stream on either side.
        for (held, next) in [
            ("java/io/FileInputStream", "java/io/FileReader"),
            ("java/io/FileReader", "java/io/FileInputStream"),
            ("java/io/FileOutputStream", "java/io/FileReader"),
            ("java/io/FileWriter", "java/io/FileReader"),
        ] {
            let mut session = held_session();
            let mut ctx = session.enter();
            open_stream(&mut ctx, held, HELD).unwrap();
            assert_eq!(open_stream(&mut ctx, next, HELD), None, "{held}, {next}");
        }

        type Change = fn(&mut HostContext<'_, '_>);
        let changes: [(&str, Change); 5] = [
            ("unknown file", |ctx| ctx.mark_file_unknown(HELD)),
            ("unknown parent", |ctx| {
                ctx.mark_path_unknown("/horizon/game/config")
            }),
            ("unknown root file contents", |ctx| {
                ctx.mark_file_unknown("/")
            }),
            ("worker", |ctx| {
                ctx.withdraw_text_readers("config/held.json")
            }),
            ("other bytes", |ctx| {
                let bytes = b"abd".to_vec();
                ctx.runtime.io_file_bytes.insert(HELD.into(), bytes);
            }),
        ];
        for (name, change) in changes {
            for collected in [false, true] {
                let mut session = held_session();
                let mut ctx = session.enter();
                let reader = open_text(&mut ctx).unwrap();
                if collected {
                    ctx.forget_stream(&reader);
                }
                assert!(ctx.only_text_readers_open_on_path(HELD), "{name}");
                change(&mut ctx);
                assert!(ctx.stream_open_on_path(HELD), "{name}");
                assert!(!ctx.only_text_readers_open_on_path(HELD), "{name}");
                assert_eq!(open_text(&mut ctx), None, "{name}, {collected}");
            }
        }
    }

    #[test]
    fn a_withdrawn_file_shares_again_once_its_readers_are_closed() {
        let mut session = held_session();
        let mut ctx = session.enter();
        let reader = open_text(&mut ctx).unwrap();
        ctx.withdraw_text_readers(HELD);
        assert_eq!(read_text(&mut ctx, &reader), Some(Value::Int(97)));
        assert_eq!(open_text(&mut ctx), None);
        close_stream(&mut ctx, "java/io/FileReader", &reader);
        open_text(&mut ctx).unwrap();
        open_text(&mut ctx).unwrap();
    }

    #[test]
    fn a_counted_temp_file_spares_only_session_files_that_exist() {
        let path = |name: &str| format!("/horizon/game/config/{name}");
        let mut host = StdHost::new();
        let names = ["held", "gone", "marked"];
        host.seed_fabric_files(
            &names.map(|name| (name.to_owned(), "x".to_owned())).into(),
            &names.map(str::to_owned).into(),
        )
        .unwrap();
        let mut session = HostSession::new(NativeJar::default(), host, Arc::new(Routes::default()));
        let mut ctx = session.enter();
        let temp = MethodRef {
            owner: "java/nio/file/Files".into(),
            name: "createTempFile".into(),
            descriptor: "(Ljava/nio/file/Path;Ljava/lang/String;Ljava/lang/String;[Ljava/nio/file/attribute/FileAttribute;)Ljava/nio/file/Path;".into(),
        };
        ctx.runtime.io_files.remove(&path("gone"));
        ctx.runtime.io_file_bytes.remove(&path("gone"));
        ctx.taint_session_files(&[path("marked")]);

        // Another directory cannot receive any of these names.
        ctx.counted_file_paths(&temp, &["config/sub".into()]);
        assert!(!ctx.runtime.io_file_unknown(&path("gone")));
        // An absent declared name may be the one the JDK picked. A mark stays.
        ctx.counted_file_paths(&temp, &["config".into()]);
        assert!(!ctx.runtime.io_file_unknown(&path("held")));
        assert!(ctx.runtime.io_file_unknown(&path("gone")));
        assert!(ctx.runtime.io_file_unknown(&path("marked")));
        // Without a trusted directory the effect is not confined.
        ctx.counted_file_paths(&temp, &[]);
        assert!(ctx.runtime.io_file_unknown(&path("held")));
    }

    /// A counted `FileChannel.open` changes the file it names at most. A name that may be an
    /// alias, no name, or a counted write through a channel leaves every declared file uncertain.
    #[test]
    fn a_counted_channel_open_spares_only_files_its_path_cannot_reach() {
        const PATHS: [&str; 4] = [
            "/horizon/game/config/named",
            "/horizon/game/config/mod/deep/a",
            "/horizon/game/config/sibling",
            "/horizon/game/packs",
        ];
        const CHANNEL: &str = "java/nio/channels/FileChannel";
        let method = |owner: &str, name: &str, descriptor: &str| MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        };
        let open = method(
            CHANNEL,
            "open",
            "(Ljava/nio/file/Path;[Ljava/nio/file/OpenOption;)Ljava/nio/channels/FileChannel;",
        );
        let mut host = StdHost::new();
        let names = ["named", "mod/deep/a", "sibling"];
        host.seed_fabric_files(
            &names.map(|name| (name.to_owned(), "x".to_owned())).into(),
            &names.map(str::to_owned).into(),
        )
        .unwrap();
        host.declare_session_folders(&BTreeSet::from(["packs".into()]))
            .unwrap();
        let session =
            |host| HostSession::new(NativeJar::default(), host, Arc::new(Routes::default()));
        let known =
            |ctx: &HostContext<'_, '_>| PATHS.map(|path| !ctx.runtime.io_file_unknown(path));

        for (paths, expect) in [
            // ServerCore's file, in both spellings of the same path.
            (&["config/servercore/config.yml"][..], [true; 4]),
            (
                &["/horizon/game/config/servercore/config.yml"][..],
                [true; 4],
            ),
            // The file, a path below it, and what is above one.
            (&["config/named"][..], [false, true, true, true]),
            (&["config/named/x"][..], [false, true, true, true]),
            (&["config/name"][..], [true; 4]),
            (&["config/mod"][..], [true, false, true, true]),
            (&["config"][..], [false, false, false, true]),
            (&["packs/a"][..], [true, true, true, false]),
            // Nothing named, or a name that may be another file's.
            (&[][..], [false; 4]),
            (&[""][..], [false; 4]),
            (&["./config/other"][..], [false; 4]),
            (&["config/link/../other"][..], [false; 4]),
            (&["config//other"][..], [false; 4]),
            (&["config/\u{fffd}"][..], [false; 4]),
            (&["/etc/other"][..], [false; 4]),
            (&["/proc/self/cwd/config/other"][..], [false; 4]),
            (&["/horizon/game2/other"][..], [false; 4]),
        ] {
            let mut session = session(host.clone());
            let mut ctx = session.enter();
            let paths: Vec<String> = paths.iter().map(|path| path.to_string()).collect();
            ctx.counted_file_paths(&open, &paths);
            ctx.note_counted_call(&open, OperandTier::Other);
            assert!(ctx.file_epoch().0, "the epoch itself stays, {paths:?}");
            assert_eq!(known(&ctx), expect, "{paths:?}");
            // A later confined open gives nothing back.
            ctx.counted_file_paths(&open, &["config/servercore/config.yml".into()]);
            assert_eq!(known(&ctx), expect, "{paths:?}");
        }

        for (owner, name, descriptor, changes) in [
            (CHANNEL, "write", "(Ljava/nio/ByteBuffer;J)I", true),
            (
                CHANNEL,
                "truncate",
                "(J)Ljava/nio/channels/FileChannel;",
                true,
            ),
            (
                CHANNEL,
                "position",
                "(J)Ljava/nio/channels/FileChannel;",
                true,
            ),
            (
                CHANNEL,
                "map",
                "(Ljava/nio/channels/FileChannel$MapMode;JJ)Ljava/nio/MappedByteBuffer;",
                true,
            ),
            (CHANNEL, "position", "()J", false),
            (CHANNEL, "size", "()J", false),
            (CHANNEL, "read", "(Ljava/nio/ByteBuffer;J)I", false),
            (
                "java/nio/channels/WritableByteChannel",
                "write",
                "(Ljava/nio/ByteBuffer;)I",
                true,
            ),
            ("java/nio/channels/Channels", "newOutputStream", "()V", true),
            ("java/nio/channels/Channels", "newInputStream", "()V", false),
            (
                "java/nio/channels/Channels",
                "newChannel",
                "(Ljava/io/OutputStream;)Ljava/nio/channels/WritableByteChannel;",
                true,
            ),
            (
                "java/nio/channels/Channels",
                "newChannel",
                "(Ljava/io/InputStream;)Ljava/nio/channels/ReadableByteChannel;",
                false,
            ),
        ] {
            let mut session = session(host.clone());
            let mut ctx = session.enter();
            ctx.counted_file_paths(&method(owner, name, descriptor), &[]);
            assert_eq!(known(&ctx), [!changes; 4], "{owner}#{name}{descriptor}");
        }

        // Without a declaration there is nothing to taint.
        let mut plain = session(StdHost::new());
        assert!(!plain.enter().session_mutation(&open));
    }

    /// A nested session file is as exact as a flat one: its parents, its siblings and a
    /// subdirectory of the same name elsewhere stay ordinary, and every local mark wins.
    #[test]
    fn a_nested_session_file_lends_nothing_to_its_directory() {
        let path = |name: &str| format!("/horizon/game/config/{name}");
        let names = ["mod/a.json", "mod/b.json", "mod/deep/c.json"];
        let mut host = StdHost::new();
        host.seed_fabric_files(
            &names.map(|name| (name.to_owned(), "{}".to_owned())).into(),
            &names.map(str::to_owned).into(),
        )
        .unwrap();
        assert_eq!(host.unknown_host_call_count(), 1, "one count per launch");
        let open = |host| HostSession::new(NativeJar::default(), host, Arc::new(Routes::default()));
        let method = |owner: &str, name: &str| MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: "()V".into(),
        };
        let epoch = |ctx: &mut HostContext<'_, '_>| {
            ctx.note_counted_call(&method("demo/Plugin", "skipped"), OperandTier::Other);
        };
        let clean = host.clone();
        let mut session = open(host);
        {
            let mut ctx = session.enter();
            epoch(&mut ctx);
            assert!(ctx.file_epoch().0);
            for other in [
                "mod",
                "mod/deep",
                "mod/other.json",
                "mod/a.json/x",
                "mod/a.jso",
                "mod/A.json",
                "a.json",
                "mod/deep/a.json",
            ] {
                assert!(ctx.runtime.io_file_unknown(&path(other)), "{other}");
            }
            // Creating the parent cannot replace what is in it.
            ctx.counted_file_paths(
                &method("java/nio/file/Files", "createDirectories"),
                &["config/mod".into()],
            );
            for name in names {
                assert!(!ctx.runtime.io_file_unknown(&path(name)), "{name}");
            }
            // A failed change of a directory reaches only the files below it.
            ctx.counted_file_paths(
                &method("java/nio/file/Files", "delete"),
                &["config/mod/deep".into()],
            );
            assert!(ctx.runtime.io_file_unknown(&path("mod/deep/c.json")));
            assert!(!ctx.runtime.io_file_unknown(&path("mod/a.json")));
            assert!(!ctx.runtime.io_file_unknown(&path("mod/b.json")));
        }
        let kept = session.finish().unwrap();
        assert!(!kept.io_file_unknown("config/mod/a.json"));
        assert!(kept.io_file_unknown("config/mod/deep/c.json"));
        assert!(kept.io_file_unknown("config/mod"));

        for (mark, a, c) in [
            ("mod", true, true),
            ("mod/deep", false, true),
            ("mod/a.json", true, false),
        ] {
            let mut session = open(clean.clone());
            let mut ctx = session.enter();
            epoch(&mut ctx);
            ctx.mark_path_unknown(&path(mark));
            assert_eq!(ctx.runtime.io_file_unknown(&path("mod/a.json")), a);
            assert_eq!(ctx.runtime.io_file_unknown(&path("mod/deep/c.json")), c);
            let bytes: BTreeMap<_, _> = ctx.session_config_snapshot().collect();
            assert_eq!(bytes[path("mod/a.json").as_str()].is_none(), a);
        }
    }

    /// The seeded parents are directories of their own, as they are on a disk. A temp file in
    /// `config` can only take a declared file's place once its parent is gone.
    #[test]
    fn a_nested_session_directory_outlives_its_file() {
        use file_attributes::{Deletion, FileKind};
        let (dir, file) = (
            "/horizon/game/config/mod",
            "/horizon/game/config/mod/a.json",
        );
        let mut host = StdHost::new();
        host.seed_fabric_files(
            &BTreeMap::from([("mod/a.json".into(), "{}".into())]),
            &BTreeSet::from(["mod/a.json".into()]),
        )
        .unwrap();
        let mut session = HostSession::new(NativeJar::default(), host, Arc::new(Routes::default()));
        let mut ctx = session.enter();
        let temp = MethodRef {
            owner: "java/nio/file/Files".into(),
            name: "createTempFile".into(),
            descriptor: "()V".into(),
        };
        assert_eq!(ctx.runtime.file_kind(dir), FileKind::Directory);
        assert_eq!(ctx.runtime.delete_path(dir), Deletion::NotEmpty);
        assert_eq!(ctx.runtime.delete_path(file), Deletion::Deleted);
        assert_eq!(ctx.runtime.file_kind(file), FileKind::Missing);
        assert_eq!(ctx.runtime.file_kind(dir), FileKind::Directory);
        assert!(ctx.runtime.io_path_answerable("config/mod/a.json"));
        ctx.counted_file_paths(&temp, &["config".into()]);
        assert!(!ctx.runtime.io_file_unknown(file));
        assert_eq!(ctx.runtime.delete_path(dir), Deletion::Deleted);
        ctx.counted_file_paths(&temp, &["config/other".into()]);
        assert!(!ctx.runtime.io_file_unknown(file));
        ctx.counted_file_paths(&temp, &["config".into()]);
        assert!(ctx.runtime.io_file_unknown(file));
    }

    #[test]
    fn nested_session_files_seed_only_exact_free_paths() {
        let seed = |mut host: StdHost, config: &[&str], session: &[&str]| {
            let before = host.persistent_io_state();
            let result = host.seed_fabric_files(
                &config.iter().map(|n| (n.to_string(), "x".into())).collect(),
                &session.iter().map(|n| n.to_string()).collect(),
            );
            if result.is_err() {
                assert_eq!(host.persistent_io_state(), before, "no partial seed");
                assert_eq!(host.unknown_host_call_count(), 0);
                assert!(host.session_config_files.is_empty());
            }
            result
        };
        let ok = ["a.json", "mod/a.json", "mod/b.json"];
        seed(StdHost::new(), &ok, &ok).unwrap();
        let long = format!("{}/{}", "d".repeat(127), "f".repeat(127));
        assert_eq!(long.len(), 255);
        seed(StdHost::new(), &[&long], &[&long]).unwrap();
        let over = format!("{long}f");
        for bad in [
            "",
            "/",
            "/mod/a",
            "mod/",
            "mod//a",
            "./a",
            "mod/.",
            "mod/./a",
            "mod/../a",
            "../a",
            "mod/..",
            "mod\\a",
            "mod/a b",
            "mod/\u{e9}",
            "mod/a\0",
            "mod/a:b",
            "mod/*",
            &over,
        ] {
            assert!(seed(StdHost::new(), &[bad], &[bad]).is_err(), "{bad:?}");
            assert!(!StdHost::is_fabric_config_name(bad), "{bad:?}");
        }
        // Not declared, not supplied, or a file and a directory at once.
        assert!(seed(StdHost::new(), &["mod/a"], &[]).is_err());
        assert!(seed(StdHost::new(), &["mod/a", "mod/b"], &["mod/a"]).is_err());
        assert!(seed(StdHost::new(), &["mod/a"], &["mod/a", "mod/b"]).is_err());
        assert!(seed(StdHost::new(), &["mod", "mod/a"], &["mod/a"]).is_err());
        assert!(seed(StdHost::new(), &["m/d", "m/d/a"], &["m/d", "m/d/a"]).is_err());
        // Jar resources share the lookup, and marks and files of the host stay as they were.
        for name in ["mod", "mod/a"] {
            let host = StdHost::new().with_resource(format!("horizon/game/config/{name}"), "r");
            assert!(seed(host, &["mod/a"], &["mod/a"]).is_err(), "{name}");
        }
        for name in ["mod", "mod/a", "mod/a/x"] {
            let path = format!("/horizon/game/config/{name}");
            let mut host = StdHost::new();
            host.mark_presented_paths_unknown([path.as_str()]);
            assert!(seed(host, &["mod/a"], &["mod/a"]).is_err(), "{name}");
            let mut host = StdHost::new();
            let (paths, mut files, bytes, dirs) = host.persistent_io_state();
            files.insert(path, "kept".into());
            host.store_persistent_io_state(paths, files, bytes, dirs)
                .unwrap();
            assert!(seed(host, &["mod/a"], &["mod/a"]).is_err(), "{name}");
        }
    }

    #[test]
    fn file_epoch_cause_follows_the_active_namespace() {
        let open = |host| HostSession::new(NativeJar::default(), host, Arc::new(Routes::default()));
        let host = StdHost::new();
        let clean = host.files_snapshot();
        let first = MethodRef {
            owner: "demo/Plugin".into(),
            name: "first".into(),
            descriptor: "()V".into(),
        };
        let later = MethodRef {
            name: "later".into(),
            ..first.clone()
        };
        let mut session = open(host);
        {
            let mut ctx = session.enter();
            ctx.note_counted_call(
                &MethodRef {
                    owner: "java/lang/Thread".into(),
                    name: "getStackTrace".into(),
                    descriptor: "()[Ljava/lang/StackTraceElement;".into(),
                },
                OperandTier::Pure,
            );
            assert_eq!(ctx.file_epoch(), (false, None));
            ctx.note_counted_call(&first, OperandTier::Pure);
            ctx.note_counted_call(&later, OperandTier::Other);
            assert_eq!(
                ctx.file_epoch(),
                (true, Some(&(first.clone(), OperandTier::Pure)))
            );
        }
        let mut host = session.finish().unwrap();
        let marked = host.files_snapshot();
        host.restore_files(clean);
        let mut session = open(host);
        assert_eq!(session.enter().file_epoch(), (false, None));
        session.enter().mark_path_unknown("/");
        assert_eq!(session.enter().file_epoch(), (true, None));
        session.enter().reset_file_marks_for_test();
        session
            .enter()
            .note_counted_call(&later, OperandTier::Other);
        assert_eq!(
            session.enter().file_epoch(),
            (true, Some(&(later, OperandTier::Other)))
        );
        let mut host = session.finish().unwrap();
        host.restore_files(marked);
        assert_eq!(
            open(host).enter().file_epoch(),
            (true, Some(&(first, OperandTier::Pure)))
        );
    }

    /// w1220 P5 stage 2: a count the caller proved file-inert stays counted and leaves the file
    /// epoch; the same count unproven, and a proven non-game member, mark it. Revert proof:
    /// making `record_file_inert_game_call` call `note_counted_call` always fails the first
    /// assertion.
    #[test]
    fn p5_a_proven_game_count_leaves_the_epoch() {
        let open = |host| HostSession::new(NativeJar::default(), host, Arc::new(Routes::default()));
        let game = MethodRef {
            owner: "net/minecraft/world/level/block/Block".into(),
            name: "registerDefaultState".into(),
            descriptor: "(Lnet/minecraft/world/level/block/state/BlockState;)V".into(),
        };
        let mut session = open(StdHost::new());
        session.enter().record_file_inert_game_call(&game).unwrap();
        assert_eq!(session.enter().file_epoch(), (false, None));
        assert_eq!(session.enter().host().unknown_host_call_count(), 1);
        session.enter().record_unknown_host_call(&game).unwrap();
        assert_eq!(
            session.enter().file_epoch(),
            (true, Some(&(game.clone(), OperandTier::Other)))
        );
        let other = MethodRef {
            owner: "demo/Block".into(),
            ..game
        };
        let mut session = open(StdHost::new());
        session.enter().record_file_inert_game_call(&other).unwrap();
        assert!(
            session.enter().file_epoch().0,
            "only game members are proven"
        );
    }

    /// w1220 P5 stage 1.3: the first-mark ladder records every epoch attempt with its slot,
    /// the one transition, per-slot member counts, and a direct root mark as such; off, it
    /// records nothing. One test: the ladder is process-wide (this thread's attempts only).
    #[test]
    fn p5_the_epoch_ladder_records_attempts_and_transitions() {
        use crate::runtime::io_epoch::ladder;
        let open = |host| HostSession::new(NativeJar::default(), host, Arc::new(Routes::default()));
        let first = MethodRef {
            owner: "demo/P5Ladder".into(),
            name: "first".into(),
            descriptor: "()V".into(),
        };
        let later = MethodRef {
            name: "later".into(),
            ..first.clone()
        };
        // Off: nothing is recorded and nothing is handed back.
        let mut session = open(StdHost::new());
        session.enter().note_counted_call(&first, OperandTier::Pure);
        assert!(ladder::take().is_none());
        ladder::enable_for_this_thread("open");
        let mut session = open(StdHost::new());
        {
            let mut ctx = session.enter();
            ctx.note_counted_call(&first, OperandTier::Pure);
            ladder::slot("0");
            ctx.note_counted_call(&later, OperandTier::Other);
            ctx.note_counted_call(&later, OperandTier::Other);
        }
        let mut direct = open(StdHost::new());
        ladder::slot("1");
        direct.enter().mark_path_unknown("/");
        direct.enter().mark_path_unknown("/");
        let recorded = ladder::take().expect("enabled");
        assert!(ladder::take().is_none(), "take stops recording");
        let first_text = "demo/P5Ladder#first()V".to_owned();
        let later_text = "demo/P5Ladder#later()V".to_owned();
        assert_eq!(
            recorded
                .transitions
                .iter()
                .map(|row| (row.slot.as_str(), row.member.as_str(), row.tier.as_str()))
                .collect::<Vec<_>>(),
            vec![
                ("open", first_text.as_str(), "Pure"),
                ("1", ladder::DIRECT, ""),
            ]
        );
        assert_eq!(recorded.rows.len(), 4, "{:?}", recorded.rows);
        assert_eq!(
            recorded
                .rows
                .iter()
                .map(|row| row.already)
                .collect::<Vec<_>>(),
            vec![false, true, true, false]
        );
        assert_eq!(
            recorded.by_slot,
            vec![
                ("open".to_owned(), vec![(first_text, 1)]),
                ("0".to_owned(), vec![(later_text, 2)]),
                ("1".to_owned(), vec![(ladder::DIRECT.to_owned(), 1)]),
            ]
        );
        assert!(recorded.causes.is_none(), "the cause list is asked for");

        // The cause list, on the same marks: each one is named, hidden or not, and the rows
        // and the marks themselves are those of a ladder without it.
        use ladder::{Site, Source};
        ladder::enable_for_this_thread("bootstrap");
        ladder::enable_causes("bootstrap callbacks");
        let mut session = open(StdHost::new());
        session.enter().note_counted_call(&first, OperandTier::Pure);
        ladder::slot("0");
        ladder::stage("client demo.Main");
        let frames = |line: u32| vec![format!("demo.Main.run(Main.java:{line})")];
        for line in [7, 7, 9] {
            let outer = ladder::enter().expect("recording");
            {
                let _paths = ladder::paths(|| vec!["/horizon/game/config/a.toml".into()]);
                session
                    .enter()
                    .note_counted_call(&later, OperandTier::Other);
            }
            // A native reached from Java that this one called settles only its own.
            let inner = ladder::enter().expect("recording");
            assert!(!inner.wants_site());
            inner.leave(None);
            assert!(outer.wants_site());
            outer.leave(Some(&frames(line)));
        }
        let native = ladder::enter().expect("recording");
        session.enter().mark_path_unknown("/");
        session
            .enter()
            .mark_file_unknown("/horizon/game/config/b.toml");
        native.leave(None);
        for _ in 0..=ladder::SITES {
            let native = ladder::enter().expect("recording");
            session.enter().note_counted_call(&first, OperandTier::Pure);
            let site = native.wants_site().then(|| frames(1));
            native.leave(site.as_deref());
        }
        assert!(session.enter().file_epoch().0);
        let recorded = ladder::take().expect("enabled");
        assert!(ladder::enter().is_none(), "take stops the cause list");
        assert_eq!(recorded.transitions.len(), 1);
        assert_eq!(
            recorded.next,
            5 + u64::from(ladder::SITES),
            "no attempt added"
        );
        let causes = recorded.causes.expect("asked for");
        assert_eq!((causes.dropped, causes.noted), (0, recorded.next + 2));
        let seen: Vec<_> = causes
            .kept
            .iter()
            .map(|c| {
                (
                    c.source,
                    c.stage.as_str(),
                    c.already,
                    c.attempts,
                    c.site.clone(),
                )
            })
            .collect();
        let main = "client demo.Main";
        assert_eq!(
            seen,
            vec![
                (Source::Counted, "bootstrap callbacks", false, 1, Site::None),
                (Source::Counted, main, true, 2, Site::Frames(frames(7))),
                (Source::Counted, main, true, 1, Site::Frames(frames(9))),
                (Source::Direct, main, true, 1, Site::None),
                (Source::Path, main, true, 1, Site::None),
                (
                    Source::Counted,
                    main,
                    true,
                    u64::from(ladder::SITES),
                    Site::Frames(frames(1)),
                ),
                (Source::Counted, main, true, 1, Site::Limit),
            ]
        );
        assert_eq!(causes.kept[1].paths, ["/horizon/game/config/a.toml"]);
        assert_eq!(causes.kept[3].paths, Vec::<String>::new());
        assert_eq!(causes.kept[4].paths, ["/horizon/game/config/b.toml"]);
        assert!(causes.kept.iter().all(|cause| !cause.worker));
    }

    /// Realpack-r14: what a run inside `with_host_io` stored joins the open session, except its
    /// counted-reachability sentinel (`reachable_taint::ALL_UNCERTAIN`): it would make every
    /// collection the session builds afterwards uncertain too (distanthorizons' greedy launch:
    /// lithium's mod list counted after DH's counted file calls).
    #[test]
    fn a_nested_runs_saturation_sentinel_stays_out_of_the_session() {
        let mut session = HostSession::new(
            NativeJar::default(),
            StdHost::new(),
            Arc::new(Routes::default()),
        );
        session
            .with_host_io(|host| {
                let mut heap = host.take_resident_heap();
                heap.fields
                    .insert(crate::runtime::reachable_taint::ALL_UNCERTAIN.into(), Value::Int(1));
                heap.fields
                    .insert("demo/Box#900|demo/Box.value:I".into(), Value::Int(42));
                host.store_resident_heap(heap)
            })
            .unwrap()
            .unwrap();
        let runtime = session.runtime.as_deref().expect("open model session");
        assert_eq!(
            runtime.fields.get("demo/Box#900|demo/Box.value:I"),
            Some(&Value::Int(42)),
            "the deposit joins the session"
        );
        assert!(
            !runtime
                .fields
                .contains_key(crate::runtime::reachable_taint::ALL_UNCERTAIN),
            "the nested run's sentinel stays out"
        );
    }

    fn empty_session() -> HostSession {
        HostSession::new(
            NativeJar::default(),
            StdHost::new(),
            Arc::new(Routes::default()),
        )
    }

    #[test]
    fn captured_block_settings_retain_identity_and_omission_charges() {
        let mut session = empty_session();
        let mut ctx = session.enter();
        let builder = ctx
            .call_member(Access::Static, block_properties_method("of", ""), None, &[])
            .unwrap();
        let marker = expect_ref(&builder).unwrap();
        let mut held = Vec::new();
        let mut missing = 0;
        for (owner, name, setter, color, bit) in [
            (
                bootstrap_constants::MAP_COLOR,
                "WOOD",
                "mapColor",
                Some((13, 9_402_184)),
                uncarried::OPAQUE_MAP_COLOR,
            ),
            (
                bootstrap_constants::MAP_COLOR,
                "COLOR_GRAY",
                "mapColor",
                Some((21, 5_000_268)),
                uncarried::OPAQUE_MAP_COLOR,
            ),
            (
                bootstrap_constants::SOUND_TYPE,
                "WOOD",
                "sound",
                None,
                uncarried::OPAQUE_SOUND_TYPE,
            ),
            (
                bootstrap_constants::SOUND_TYPE,
                "STONE",
                "sound",
                None,
                uncarried::OPAQUE_SOUND_TYPE,
            ),
            (
                bootstrap_constants::SOUND_TYPE,
                "NETHER_WOOD",
                "sound",
                None,
                uncarried::OPAQUE_SOUND_TYPE,
            ),
            (
                bootstrap_constants::SOUND_TYPE,
                "CHERRY_WOOD_HANGING_SIGN",
                "sound",
                None,
                uncarried::OPAQUE_SOUND_TYPE,
            ),
        ] {
            let desc = format!("L{owner};");
            let field = block_member(owner, name, &desc);
            let val = ctx
                .call_member(Access::GetStatic, field.clone(), None, &[])
                .unwrap();
            assert!(matches!(&val, Value::Host(h) if h.canonical()));
            assert_eq!(
                val,
                ctx.call_member(Access::GetStatic, field, None, &[])
                    .unwrap()
            );
            assert!(!held.contains(&val));
            if let Some((id, rgb)) = color {
                for (field, expected) in [("id", id), ("col", rgb)] {
                    assert_eq!(
                        ctx.call_member(
                            Access::GetField,
                            block_member(owner, field, "I"),
                            Some(&val),
                            &[]
                        )
                        .unwrap(),
                        Value::Int(expected)
                    );
                }
            }
            let setter = block_properties_method(setter, &desc);
            assert_eq!(
                ctx.call_member(
                    Access::Virtual,
                    setter,
                    Some(&builder),
                    std::slice::from_ref(&val)
                )
                .unwrap(),
                builder
            );
            missing |= bit;
            assert_eq!(
                ctx.host().block_property_builders[marker].uncarried(),
                missing
            );
            held.push(val);
        }
        assert_eq!(ctx.host().unknown_host_call_count(), 0);
    }

    #[test]
    fn counted_block_fields_can_be_stored_but_not_observed() {
        // A NeoForge game surface keeps every MapColor but ICE and WATER, and every SoundType,
        // counted (`get_static`'s bootstrap gate), so these reads are still opaque sources.
        // On Fabric the captured constants answer exactly instead
        // (`captured_constants_are_exact_values_not_counted_sources`).
        let mut session = HostSession::new(
            NativeJar::default(),
            StdHost::new().with_neoforge_game_classes(true),
            Arc::new(Routes::default()),
        );
        let mut ctx = session.enter();
        let member = |owner: &str, name: &str, descriptor: &str| MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        };
        let properties = |name: &str, parameters: &str| {
            member(
                BLOCK_PROPERTIES_CLASS,
                name,
                &format!("({parameters}){BLOCK_PROPERTIES_DESC}"),
            )
        };
        let builder = ctx
            .call_member(Access::Static, properties("of", ""), None, &[])
            .unwrap();
        let marker = expect_ref(&builder).unwrap();
        let strength = properties("strength", "FF");
        assert_eq!(
            ctx.call_member(
                Access::Virtual,
                strength,
                Some(&builder),
                &[Value::Float(2.0), Value::Float(3.0)]
            )
            .unwrap(),
            builder
        );
        let mut expected = 0;
        let sound = "net/minecraft/world/level/block/SoundType";
        for (owner, name, method, kind) in [
            // An unordered declaration can visit any of these counted
            // fields first. Each is an opaque store, never a sound answer.
            (sound, "SAND", "sound", uncarried::OPAQUE_SOUND_TYPE),
            (
                sound,
                "NETHER_BRICKS",
                "sound",
                uncarried::OPAQUE_SOUND_TYPE,
            ),
            (sound, "MUD_BRICKS", "sound", uncarried::OPAQUE_SOUND_TYPE),
            (sound, "DEEPSLATE", "sound", uncarried::OPAQUE_SOUND_TYPE),
            (sound, "WET_GRASS", "sound", uncarried::OPAQUE_SOUND_TYPE),
            (sound, "CORAL_BLOCK", "sound", uncarried::OPAQUE_SOUND_TYPE),
            (sound, "ROOTED_DIRT", "sound", uncarried::OPAQUE_SOUND_TYPE),
            (sound, "HONEY_BLOCK", "sound", uncarried::OPAQUE_SOUND_TYPE),
            (
                bootstrap_constants::MAP_COLOR,
                "GRASS",
                "mapColor",
                uncarried::OPAQUE_MAP_COLOR,
            ),
            (
                "net/minecraft/world/level/block/SoundType",
                "GRASS",
                "sound",
                uncarried::OPAQUE_SOUND_TYPE,
            ),
            (
                bootstrap_constants::MAP_COLOR,
                "COLOR_BLUE",
                "mapColor",
                uncarried::OPAQUE_MAP_COLOR,
            ),
        ] {
            let desc = format!("L{owner};");
            let source = member(owner, name, &desc);
            let value = ctx
                .call_member(Access::GetStatic, source.clone(), None, &[])
                .unwrap();
            assert_eq!(unknown_value_call(&value).as_ref(), Some(&source));
            let before = ctx.host().unknown_host_call_count();
            let setter = properties(method, &desc);
            let result = ctx
                .call_member(
                    Access::Virtual,
                    setter.clone(),
                    Some(&builder),
                    std::slice::from_ref(&value),
                )
                .unwrap();
            assert_eq!(result, builder);
            assert_eq!(ctx.host().calls().last(), Some(&setter));
            expected |= kind;
            let row = &ctx.host().block_property_builders[marker];
            assert_eq!(row.uncarried(), expected);
            assert_eq!(row.unknown_bits(), 0);
            assert!(matches!(
                ctx.call_member(Access::Virtual, member("java/lang/Object", "hashCode", "()I"), Some(&value), &[]),
                Err(NativeError::UnknownValueUsed { call }) if call == source
            ));
            assert_eq!(ctx.host().unknown_host_call_count(), before);
        }
        assert_eq!(ctx.host().unknown_host_call_count(), 11);
        assert_eq!(
            ctx.host().block_properties(marker).unwrap()["destroyTime"],
            "2"
        );
        assert_eq!(
            ctx.host().block_properties(marker).unwrap()["explosionResistance"],
            "3"
        );
        assert_eq!(
            ctx.call_member(
                Access::Virtual,
                properties("noOcclusion", ""),
                Some(&builder),
                &[]
            )
            .unwrap(),
            builder
        );
        assert_eq!(
            ctx.host().block_properties(marker).unwrap()["noOcclusion"],
            "true"
        );
        let field = member(
            BLOCK_PROPERTIES_CLASS,
            "soundType",
            "Lnet/minecraft/world/level/block/SoundType;",
        );
        let answer = ctx
            .call_member(Access::GetField, field.clone(), Some(&builder), &[])
            .unwrap();
        assert_eq!(unknown_value_call(&answer), Some(field));
        assert_eq!(ctx.host().unknown_host_call_count(), 12);
    }

    /// w1220-p1: on the Fabric surface every captured 26.3 `MapColor` and `SoundType` constant
    /// is its own canonical value (no count), the `PushReaction` and `OffsetType` constants are
    /// the modelled game enum markers, and each builder setter returns the builder itself while
    /// keeping its omission charge for the declaration. Numbers are the offline capture's.
    #[test]
    fn captured_constants_are_exact_values_not_counted_sources() {
        let mut session = empty_session();
        let mut ctx = session.enter();
        let builder = ctx
            .call_member(Access::Static, block_properties_method("of", ""), None, &[])
            .unwrap();
        let marker = expect_ref(&builder).unwrap().to_owned();
        let color = bootstrap_constants::MAP_COLOR;
        let sound = bootstrap_constants::SOUND_TYPE;
        let mut seen = Vec::new();
        // (owner, field, setter, captured (id, col), omission bit)
        for (owner, name, setter, numbers, bit) in [
            (
                color,
                "STONE",
                "mapColor",
                Some((11, 7_368_816)),
                uncarried::OPAQUE_MAP_COLOR,
            ),
            (
                color,
                "PLANT",
                "mapColor",
                Some((7, 31_744)),
                uncarried::OPAQUE_MAP_COLOR,
            ),
            (
                color,
                "COLOR_BLACK",
                "mapColor",
                Some((29, 1_644_825)),
                uncarried::OPAQUE_MAP_COLOR,
            ),
            (
                color,
                "TERRACOTTA_WHITE",
                "mapColor",
                Some((36, 13_742_497)),
                uncarried::OPAQUE_MAP_COLOR,
            ),
            (sound, "GRASS", "sound", None, uncarried::OPAQUE_SOUND_TYPE),
            (sound, "WOOL", "sound", None, uncarried::OPAQUE_SOUND_TYPE),
            (sound, "EMPTY", "sound", None, uncarried::OPAQUE_SOUND_TYPE),
        ] {
            let desc = format!("L{owner};");
            let field = block_member(owner, name, &desc);
            let value = ctx
                .call_member(Access::GetStatic, field.clone(), None, &[])
                .unwrap();
            assert!(matches!(&value, Value::Host(h) if h.canonical()), "{name}");
            assert!(!seen.contains(&value), "{name} aliases an earlier constant");
            if let Some((id, col)) = numbers {
                for (int_field, expected) in [("id", id), ("col", col)] {
                    assert_eq!(
                        ctx.call_member(
                            Access::GetField,
                            block_member(owner, int_field, "I"),
                            Some(&value),
                            &[]
                        )
                        .unwrap(),
                        Value::Int(expected),
                        "{name}.{int_field}"
                    );
                }
            }
            let answer = ctx
                .call_member(
                    Access::Virtual,
                    block_properties_method(setter, &desc),
                    Some(&builder),
                    std::slice::from_ref(&value),
                )
                .unwrap();
            assert_eq!(answer, builder);
            assert_ne!(
                ctx.host().block_property_builders[marker.as_str()].uncarried() & bit,
                0
            );
            seen.push(value);
        }
        // Enum constants: the modelled marker, in captured declaration order.
        for (owner, names, setter, bit) in [
            (
                bootstrap_constants::PUSH_REACTION,
                &["PUSH_PULL", "PUSH", "POPPED", "IMMOVEABLE", "IGNORE_ENTITY"][..],
                "pushReaction",
                uncarried::OPAQUE_PUSH_REACTION,
            ),
            (
                bootstrap_constants::OFFSET_TYPE,
                &["NONE", "XZ", "XYZ"][..],
                "offsetType",
                uncarried::block_setting("offsetType"),
            ),
        ] {
            let desc = format!("L{owner};");
            for name in names {
                let value = ctx
                    .call_member(
                        Access::GetStatic,
                        block_member(owner, name, &desc),
                        None,
                        &[],
                    )
                    .unwrap();
                assert_eq!(value, Value::Ref(Some(format!("enum/{owner}/{name}"))));
                let answer = ctx
                    .call_member(
                        Access::Virtual,
                        block_properties_method(setter, &desc),
                        Some(&builder),
                        std::slice::from_ref(&value),
                    )
                    .unwrap();
                assert_eq!(answer, builder, "{setter}({name})");
            }
            assert_ne!(
                ctx.host().block_property_builders[marker.as_str()].uncarried() & bit,
                0
            );
        }
        assert_eq!(ctx.host().unknown_host_call_count(), 0);
        // Not a 26.3 constant: still unknown, still counted.
        let missing = block_member(color, "NOT_A_COLOR", &format!("L{color};"));
        let value = ctx
            .call_member(Access::GetStatic, missing.clone(), None, &[])
            .unwrap();
        assert_eq!(unknown_value_call(&value), Some(missing));
        assert_eq!(ctx.host().unknown_host_call_count(), 1);
        // 26.3 `offsetType` is not a plain store (javap: `arg.ordinal()`, then a tableswitch), so
        // a null argument throws a NullPointerException there. Never the builder: counted, as
        // `block_setter_effect` refuses every null setter argument.
        let offset = format!("L{};", bootstrap_constants::OFFSET_TYPE);
        let method = block_properties_method("offsetType", &offset);
        let answer = ctx
            .call_member(
                Access::Virtual,
                method.clone(),
                Some(&builder),
                &[Value::Ref(None)],
            )
            .unwrap();
        assert_ne!(answer, builder);
        assert_eq!(unknown_value_call(&answer), Some(method));
        assert_eq!(ctx.host().unknown_host_call_count(), 2);
    }

    fn block_member(owner: &str, name: &str, descriptor: &str) -> MethodRef {
        MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        }
    }

    fn block_properties_method(name: &str, params: &str) -> MethodRef {
        block_member(
            BLOCK_PROPERTIES_CLASS,
            name,
            &format!("({params}){BLOCK_PROPERTIES_DESC}"),
        )
    }

    #[test]
    fn opaque_block_stores_invalidate_only_the_written_field() {
        let mut session = empty_session();
        let mut ctx = session.enter();
        let builder = ctx
            .call_member(Access::Static, block_properties_method("of", ""), None, &[])
            .unwrap();
        let id = block_member(
            BLOCK_PROPERTIES_CLASS,
            "id",
            "Lnet/minecraft/resources/ResourceKey;",
        );
        ctx.call_member(
            Access::PutField,
            id.clone(),
            Some(&builder),
            &[Value::Ref(None)],
        )
        .unwrap();
        for (owner, name, setter, field, field_type) in [
            (
                bootstrap_constants::MAP_COLOR,
                "GRASS",
                "mapColor",
                "mapColor",
                "Ljava/util/function/Function;",
            ),
            (
                "net/minecraft/world/level/block/SoundType",
                "GRASS",
                "sound",
                "soundType",
                "Lnet/minecraft/world/level/block/SoundType;",
            ),
            (
                "net/minecraft/world/level/material/PushReaction",
                "POPPED",
                "pushReaction",
                "pushReaction",
                "Lnet/minecraft/world/level/material/PushReaction;",
            ),
        ] {
            let field = block_member(BLOCK_PROPERTIES_CLASS, field, field_type);
            let desc = format!("L{owner};");
            ctx.call_member(
                Access::PutField,
                field.clone(),
                Some(&builder),
                &[Value::Ref(None)],
            )
            .unwrap();
            assert_eq!(
                ctx.call_member(Access::GetField, field.clone(), Some(&builder), &[])
                    .unwrap(),
                Value::Ref(None)
            );
            let arg = ctx
                .call_member(
                    Access::GetStatic,
                    block_member(owner, name, &desc),
                    None,
                    &[],
                )
                .unwrap();
            assert_eq!(
                ctx.call_member(
                    Access::Virtual,
                    block_properties_method(setter, &desc),
                    Some(&builder),
                    &[arg]
                )
                .unwrap(),
                builder
            );
            let answer = ctx
                .call_member(Access::GetField, field.clone(), Some(&builder), &[])
                .unwrap();
            assert_eq!(unknown_value_call(&answer), Some(field));
            assert_eq!(
                ctx.call_member(Access::GetField, id.clone(), Some(&builder), &[])
                    .unwrap(),
                Value::Ref(None)
            );
        }
        // Three counted field reads after the stores. The three arguments are captured 26.3
        // constants (w1220-p1), exact values rather than counted reads.
        assert_eq!(ctx.host().unknown_host_call_count(), 3);
    }

    #[test]
    fn inferred_blocks_count_omitted_settings_per_snapshot() {
        let mut session = empty_session();
        let mut ctx = session.enter();
        let registry = ctx
            .runtime
            .host
            .get_static(&block_member(
                "net/minecraft/core/registries/BuiltInRegistries",
                "BLOCK",
                "Lnet/minecraft/core/DefaultedRegistry;",
            ))
            .unwrap();
        let build = |host: &mut StdHost, builder: &Value, id: &str, serial: usize| {
            let block = Value::Host(HostRef::new(
                HostKind::JarObject,
                format!("demo/Block#{serial}"),
            ));
            host.invoke_instance(
                &block_properties_method("setId", "Lnet/minecraft/resources/ResourceKey;"),
                builder,
                &[host_ids::resource_key_named(
                    "minecraft:block",
                    &format!("demo:{id}"),
                )],
            )
            .unwrap();
            host.invoke_instance(
                &block_member(
                    BLOCK_CLASS,
                    "<init>",
                    &format!("({BLOCK_PROPERTIES_DESC})V"),
                ),
                &block,
                std::slice::from_ref(builder),
            )
            .unwrap();
            block
        };
        let register = |host: &mut StdHost, id: &str, block: &Value| {
            let method = block_member(
                "net/minecraft/core/Registry",
                "register",
                "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/Identifier;Ljava/lang/Object;)Ljava/lang/Object;",
            );
            assert_eq!(
                host.invoke(
                    &method,
                    &[
                        registry.clone(),
                        identifier_value("demo", id),
                        block.clone()
                    ]
                )
                .unwrap(),
                *block
            );
            matches!(
                host.registrations().last().unwrap().declaration,
                Some(RegistryDeclaration::Block { .. })
            )
        };
        let check = |host: &StdHost, expected: [usize; 3]| {
            let actual = [0, 1, 2]
                .map(|index| uncarried::BLOCK_KEYS[index].1)
                .map(|key| host.unknown_host_calls.get(key).copied().unwrap_or(0));
            assert_eq!(actual, expected, "{:?}", host.unknown_host_calls());
        };

        let builder = ctx
            .call_member(Access::Static, block_properties_method("of", ""), None, &[])
            .unwrap();
        let color_desc = format!("L{};", bootstrap_constants::MAP_COLOR);
        let ice = ctx
            .call_member(
                Access::GetStatic,
                block_member(bootstrap_constants::MAP_COLOR, "ICE", &color_desc),
                None,
                &[],
            )
            .unwrap();
        assert_eq!(
            ctx.call_member(
                Access::Virtual,
                block_properties_method("mapColor", &color_desc),
                Some(&builder),
                std::slice::from_ref(&ice)
            )
            .unwrap(),
            builder
        );
        let known = build(ctx.runtime.host, &builder, "known", 1);
        for (owner, name, setter) in [
            (bootstrap_constants::MAP_COLOR, "GRASS", "mapColor"),
            (bootstrap_constants::MAP_COLOR, "COLOR_BLUE", "mapColor"),
            (
                "net/minecraft/world/level/block/SoundType",
                "GRASS",
                "sound",
            ),
            (
                "net/minecraft/world/level/material/PushReaction",
                "POPPED",
                "pushReaction",
            ),
        ] {
            let desc = format!("L{owner};");
            let arg = ctx
                .call_member(
                    Access::GetStatic,
                    block_member(owner, name, &desc),
                    None,
                    &[],
                )
                .unwrap();
            assert_eq!(
                ctx.call_member(
                    Access::Virtual,
                    block_properties_method(setter, &desc),
                    Some(&builder),
                    &[arg]
                )
                .unwrap(),
                builder
            );
        }
        // GRASS, COLOR_BLUE, SoundType.GRASS and POPPED are captured 26.3 constants (w1220-p1):
        // exact values, not counted reads. The omission charges below are unchanged.
        assert_eq!(ctx.host().unknown_host_call_count(), 0);
        let host = &mut *ctx.runtime.host;
        let opaque = build(host, &builder, "opaque", 2);
        // The first block retains its earlier row when the builder changes.
        assert!(register(host, "known", &known));
        check(host, [1, 0, 0]);
        assert!(register(host, "opaque", &opaque));
        check(host, [2, 1, 1]);
        assert_eq!(host.unknown_host_call_count(), 4);

        // An explicit adapter and an unknown required facet both leave no
        // inferred declaration. The unknown facet keeps its own count.
        host.declared_registrations
            .insert("minecraft:block/demo:explicit".into());
        let explicit = build(host, &builder, "explicit", 3);
        assert!(!register(host, "explicit", &explicit));
        check(host, [2, 1, 1]);
        assert_eq!(host.unknown_host_call_count(), 4);
        let params = "Lnet/minecraft/world/level/block/state/BlockBehaviour;";
        for (serial, factory, source) in [(4, "ofFullCopy", &opaque), (6, "ofLegacyCopy", &known)] {
            let copy = host
                .invoke(
                    &block_properties_method(factory, params),
                    // Both copies have all three omissions, including one
                    // from a block built before the opaque stores.
                    std::slice::from_ref(source),
                )
                .unwrap();
            let before = host.unknown_host_call_count();
            let id = format!("unknown_{serial}");
            let block = build(host, &copy, &id, serial);
            assert!(!register(host, &id, &block));
            assert_eq!(host.unknown_host_call_count(), before + 1);
            // Restore just the facets needed for inference. Rewriting the
            // color still cannot add it to the declaration's vocabulary.
            for (name, args, values) in [
                ("noCollision", "", vec![]),
                ("strength", "F", vec![Value::Float(1.0)]),
                ("friction", "F", vec![Value::Float(0.6)]),
                ("requiresCorrectToolForDrops", "", vec![]),
                ("mapColor", color_desc.as_str(), vec![ice.clone()]),
            ] {
                host.invoke_instance(&block_properties_method(name, args), &copy, &values)
                    .unwrap();
            }
            let id = format!("restored_{serial}");
            let restored = build(host, &copy, &id, serial + 1);
            assert!(register(host, &id, &restored));
            assert_eq!(host.unknown_host_call_count(), before + 4);
        }
        check(host, [4, 3, 3]);
        let dyed = host
            .invoke(&block_properties_method("of", ""), &[])
            .unwrap();
        let dye = Value::Host(HostRef::new(
            HostKind::JarObject,
            "net/minecraft/world/item/DyeColor#01",
        ));
        let method = block_properties_method("mapColor", "Lnet/minecraft/world/item/DyeColor;");
        let before = host.unknown_host_call_count();
        assert_eq!(host.invoke_instance(&method, &dyed, &[dye]).unwrap(), dyed);
        assert_eq!(host.unknown_host_call_count(), before + 1);
        let block = build(host, &dyed, "dyed", 9);
        check(host, [4, 3, 3]);
        assert!(register(host, "dyed", &block));
        check(host, [5, 3, 3]);
        // Exercise real inferred registrations, including repeated
        // stores and an opaque callback that must never be invoked.
        for (serial, (name, param, arg)) in [
            (
                "mapColor",
                color_desc.as_str(),
                host.get_static(&block_member(
                    bootstrap_constants::MAP_COLOR,
                    "WATER",
                    &color_desc,
                ))
                .unwrap(),
            ),
            (
                "mapColor",
                "Ljava/util/function/Function;",
                Value::Host(HostRef::new(HostKind::Callback, "demo/function")),
            ),
            (
                "lightLevel",
                "Ljava/util/function/ToIntFunction;",
                Value::Host(HostRef::new(HostKind::Callback, "demo/light")),
            ),
            (
                "instrument",
                "Lnet/minecraft/world/level/block/state/properties/NoteBlockInstrument;",
                Value::Host(HostRef::new(
                    HostKind::JarObject,
                    "net/minecraft/world/level/block/state/properties/NoteBlockInstrument#01",
                )),
            ),
            (
                "offsetType",
                "Lnet/minecraft/world/level/block/state/BlockBehaviour$OffsetType;",
                Value::Host(HostRef::new(
                    HostKind::JarObject,
                    "net/minecraft/world/level/block/state/BlockBehaviour$OffsetType#01",
                )),
            ),
            (
                "pushReaction",
                "Lnet/minecraft/world/level/material/PushReaction;",
                Value::Host(HostRef::new(
                    HostKind::JarObject,
                    "net/minecraft/world/level/material/PushReaction#01",
                )),
            ),
            ("noLootTable", "", Value::Void),
            ("replaceable", "", Value::Void),
            ("ignitedByLava", "", Value::Void),
        ]
        .into_iter()
        .enumerate()
        {
            let builder = host
                .invoke(&block_properties_method("of", ""), &[])
                .unwrap();
            let method = block_properties_method(name, param);
            let args = if param.is_empty() {
                &[][..]
            } else {
                std::slice::from_ref(&arg)
            };
            for _ in 0..2 {
                assert_eq!(
                    host.invoke_instance(&method, &builder, args).unwrap(),
                    builder
                );
            }
            let id = format!("omitted_{serial}");
            let block = build(host, &builder, &id, 10 + serial);
            let key = uncarried::BLOCK_KEYS
                .iter()
                .find(|(n, _)| *n == name)
                .unwrap()
                .1;
            let before = host.unknown_host_calls.get(key).copied().unwrap_or(0);
            assert!(register(host, &id, &block));
            assert_eq!(
                host.unknown_host_calls.get(key).copied(),
                Some(before + 1),
                "{name} {param}"
            );
        }
        // An unknown setter sets facet::ALL, never an omission bit.
        let unrelated = host
            .invoke(&block_properties_method("of", ""), &[])
            .unwrap();
        host.invoke_instance(
            &block_properties_method("setFlammable", ""),
            &unrelated,
            &[],
        )
        .unwrap();
        let row = &host.block_property_builders[expect_ref(&unrelated).unwrap()];
        assert_eq!(row.unknown_bits(), facet::ALL);
        assert_eq!(row.uncarried(), 0);
    }

    /// Produce an actual CLASS-retained @Mixin plus a concrete getter,
    /// an @Accessor interface or an adversarial variant. No fixture names
    /// enter the production selection.
    fn property_mixin_bytes(field: &str, method: &str, interface: bool, injector: bool) -> Vec<u8> {
        let mut out = mixin_class_bytes("demo/mixin/Extras", BLOCK_PROPERTIES_CLASS);
        let annotation = out.split_off(out.len() - 20);
        out.truncate(out.len() - 14);
        // Additional UTF8s #9..#18, name/type #19 and fieldref #20.
        out[8..10].copy_from_slice(&21u16.to_be_bytes());
        for s in [
            field,
            "Ljava/lang/Object;",
            method,
            "()Ljava/lang/Object;",
            "Code",
            "RuntimeVisibleAnnotations",
            "Lorg/spongepowered/asm/mixin/Unique;",
            "Lorg/spongepowered/asm/mixin/gen/Accessor;",
            if injector {
                "Lorg/spongepowered/asm/mixin/injection/Inject;"
            } else {
                "unused"
            },
            "RuntimeInvisibleAnnotations",
        ] {
            out.push(1);
            out.extend_from_slice(&(s.len() as u16).to_be_bytes());
            out.extend_from_slice(s.as_bytes());
        }
        out.extend_from_slice(&[12, 0, 9, 0, 10, 9, 0, 2, 0, 19]);
        if interface {
            out.extend_from_slice(&[
                6, 1, 0, 2, 0, 4, 0, 0, 0, 0, 0, 1, // public abstract interface, one method
                4, 1, 0, 11, 0, 12, 0, 1, 0, 14, 0, 0, 0, 11, 0, 1, 0, 16, 0, 1, 0, 7, b's', 0,
                9, // @Accessor(field)
            ]);
        } else {
            out.extend_from_slice(&[
                0,
                0x21,
                0,
                2,
                0,
                4,
                0,
                0,
                0,
                1, // class with one @Unique field
                0,
                2,
                0,
                9,
                0,
                10,
                0,
                1,
                0,
                14,
                0,
                0,
                0,
                6,
                0,
                1,
                0,
                15,
                0,
                0,
                0,
                1,
                0,
                1,
                0,
                11,
                0,
                12,
                0,
                if injector { 2 } else { 1 }, // getter
                0,
                13,
                0,
                0,
                0,
                17,
                0,
                1,
                0,
                1,
                0,
                0,
                0,
                5,
                0x2a,
                0xb4,
                0,
                20,
                0xb0,
                0,
                0,
                0,
                0,
            ]);
            if injector {
                // A method with an invisible injection annotation cannot
                // qualify even if its bytecode has the shape of a getter.
                out.extend_from_slice(&[0, 18, 0, 0, 0, 6, 0, 1, 0, 17, 0, 0]);
            }
        }
        out.extend_from_slice(&[0, 1]);
        out.extend_from_slice(&annotation);
        out
    }

    #[test]
    fn opaque_block_stores_accept_only_disjoint_accessor_mixins() {
        for (field, method, interface, injector, allowed) in [
            ("extra", "getExtra", false, false, true),
            ("extra", "getExtra", true, false, true),
            ("soundType", "getExtra", false, false, false),
            ("mapColor", "getExtra", true, false, false),
            ("extra", "pushReaction", false, false, false),
            ("extra", "getExtra", false, true, false),
        ] {
            let bytes = property_mixin_bytes(field, method, interface, injector);
            let jar=jar_from_entries(&[
                ("demo/mixin/Extras.class",&bytes),
                ("demo.mixins.json",br#"{"package":"demo.mixin","mixins":["Extras"]}"#),
                ("fabric.mod.json",br#"{"schemaVersion":1,"id":"demo","version":"1.0","mixins":["demo.mixins.json"]}"#)
            ]);
            // A NeoForge surface keeps MapColor.NONE a counted read, so the setter's argument
            // is an opaque source and the accessor-mixin gate applies (on Fabric NONE is a
            // captured exact constant, checked below).
            let mut session = HostSession::new(
                jar.clone(),
                StdHost::new().with_neoforge_game_classes(true),
                Arc::new(Routes::default()),
            );
            let mut ctx = session.enter();
            assert!(ctx.runtime.has_mixin_for_target(BLOCK_PROPERTIES_CLASS));
            assert_eq!(
                ctx.runtime.block_property_mixins_are_accessors(),
                allowed,
                "{field} {method} {interface} {injector}"
            );
            let builder = ctx
                .call_member(Access::Static, block_properties_method("of", ""), None, &[])
                .unwrap();
            let desc = format!("L{};", bootstrap_constants::MAP_COLOR);
            let color = ctx
                .call_member(
                    Access::GetStatic,
                    block_member(bootstrap_constants::MAP_COLOR, "NONE", &desc),
                    None,
                    &[],
                )
                .unwrap();
            let setter = block_properties_method("mapColor", &desc);
            let result = ctx
                .call_member(Access::Virtual, setter.clone(), Some(&builder), &[color])
                .unwrap();
            if allowed {
                assert_eq!(result, builder);
                assert_eq!(ctx.host().unknown_host_call_count(), 1);
            } else {
                assert_eq!(unknown_value_call(&result), Some(setter.clone()));
                assert_eq!(ctx.host().unknown_host_call_count(), 2);
            }
            // On Fabric MapColor.NONE is a captured 26.3 constant (w1220-p1): an exact value,
            // no opaque store, so the setter answers like any modelled setter, the builder.
            let mut session = HostSession::new(jar, StdHost::new(), Arc::new(Routes::default()));
            let mut ctx = session.enter();
            let builder = ctx
                .call_member(Access::Static, block_properties_method("of", ""), None, &[])
                .unwrap();
            let color = ctx
                .call_member(
                    Access::GetStatic,
                    block_member(bootstrap_constants::MAP_COLOR, "NONE", &desc),
                    None,
                    &[],
                )
                .unwrap();
            let result = ctx
                .call_member(Access::Virtual, setter, Some(&builder), &[color])
                .unwrap();
            assert_eq!(result, builder);
            assert_eq!(ctx.host().unknown_host_call_count(), 0);
        }
    }

    #[test]
    fn only_prepared_routes_store_opaque_fields_and_preserve_registration_identity() {
        // Every 26.3 PushReaction constant is now an exact value (w1220-p1), so the counted
        // source is a MapColor read on a NeoForge surface, which keeps it counted.
        let mut session = HostSession::new(
            NativeJar::default(),
            StdHost::new().with_neoforge_game_classes(true),
            Arc::new(Routes::default()),
        );
        let mut ctx = session.enter();
        let factory = block_properties_method("of", "");
        let desc = "Lnet/minecraft/world/level/material/MapColor;";
        let reaction = block_properties_method("mapColor", desc);
        let source = block_member(bootstrap_constants::MAP_COLOR, "GRASS", desc);
        let popped = ctx
            .call_member(Access::GetStatic, source.clone(), None, &[])
            .unwrap();

        // An untrusted jar frame may hold text spelling the very same
        // tracked marker. It keeps the ordinary counted boundary.
        let plain = ctx
            .call_member(Access::Static, factory.clone(), None, &[])
            .unwrap();
        let mut stack = Vec::new();
        assert!(
            ctx.runtime
                .dispatch_unknown_arguments(
                    &reaction,
                    0xb6,
                    Some(&plain),
                    std::slice::from_ref(&popped),
                    &mut stack,
                    false
                )
                .unwrap()
        );
        assert_eq!(unknown_value_call(&stack[0]), Some(reaction.clone()));
        assert_eq!(
            ctx.host().block_property_builders[expect_ref(&plain).unwrap()].uncarried(),
            0
        );

        let registry = ctx
            .call_member(
                Access::GetStatic,
                block_member(
                    "net/minecraft/core/registries/BuiltInRegistries",
                    "BLOCK",
                    "Lnet/minecraft/core/DefaultedRegistry;",
                ),
                None,
                &[],
            )
            .unwrap();
        for (id, kind) in [("lever", "Identifier"), ("button", "ResourceKey")] {
            let key = host_ids::resource_key_named("minecraft:block", &format!("demo:{id}"));
            let builder = ctx
                .call_member(Access::Static, factory.clone(), None, &[])
                .unwrap();
            assert_eq!(
                ctx.call_member(
                    Access::Virtual,
                    reaction.clone(),
                    Some(&builder),
                    std::slice::from_ref(&popped)
                )
                .unwrap(),
                builder
            );
            ctx.call_member(
                Access::Virtual,
                block_properties_method("setId", "Lnet/minecraft/resources/ResourceKey;"),
                Some(&builder),
                std::slice::from_ref(&key),
            )
            .unwrap();
            let block = ctx
                .call_member(
                    Access::Constructor,
                    block_member(
                        BLOCK_CLASS,
                        "<init>",
                        &format!("({BLOCK_PROPERTIES_DESC})V"),
                    ),
                    None,
                    &[builder],
                )
                .unwrap();
            assert!(jar_object::is_object(&block));
            let register = block_member(
                "net/minecraft/core/Registry",
                "register",
                &format!(
                    "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/{kind};Ljava/lang/Object;)Ljava/lang/Object;"
                ),
            );
            let name = if kind == "Identifier" {
                identifier_value("demo", id)
            } else {
                key
            };
            let before = ctx.host().unknown_host_call_count();
            let returned = ctx
                .call_member(
                    Access::Static,
                    register.clone(),
                    None,
                    &[registry.clone(), name, block.clone()],
                )
                .unwrap();
            assert_eq!(returned, block);
            assert_eq!(ctx.host().counted_unknown_method_calls(&register), 0);
            assert_eq!(ctx.host().unknown_host_call_count(), before + 1);
            let entry = ctx.host().registrations().last().unwrap();
            assert_eq!(entry.id, format!("demo:{id}"));
            assert!(matches!(
                entry.declaration,
                Some(RegistryDeclaration::Block { .. })
            ));
        }
        assert_eq!(ctx.host().counted_unknown_method_calls(&source), 1);
        assert_eq!(ctx.host().counted_unknown_method_calls(&reaction), 1);
        let other = ctx
            .call_member(
                Access::GetStatic,
                // Not a 26.3 constant: a counted read the opaque table does not list.
                MethodRef {
                    name: "NOT_A_COLOR".into(),
                    ..source
                },
                None,
                &[],
            )
            .unwrap();
        let builder = ctx.call_member(Access::Static, factory, None, &[]).unwrap();
        let result = ctx
            .call_member(Access::Virtual, reaction.clone(), Some(&builder), &[other])
            .unwrap();
        assert_eq!(unknown_value_call(&result), Some(reaction));
    }

    #[test]
    fn opaque_block_stores_require_the_exact_source_receiver_and_overload() {
        let mut session = empty_session();
        let mut ctx = session.enter();
        let color = MethodRef {
            owner: bootstrap_constants::MAP_COLOR.into(),
            name: "GRASS".into(),
            descriptor: "Lnet/minecraft/world/level/material/MapColor;".into(),
        };
        let setter = MethodRef {
            owner: BLOCK_PROPERTIES_CLASS.into(),
            name: "mapColor".into(),
            descriptor: format!("({}){BLOCK_PROPERTIES_DESC}", color.descriptor),
        };
        let factory = MethodRef {
            name: "of".into(),
            descriptor: format!("(){BLOCK_PROPERTIES_DESC}"),
            ..setter.clone()
        };
        let builder = ctx.call_member(Access::Static, factory, None, &[]).unwrap();
        // An opaque value from another host cannot stand for a read counted here.
        assert!(
            !ctx.runtime
                .store_opaque_block_property(&setter, &builder, &[unknown_value(&color)])
                .unwrap()
        );
        let value = ctx
            .call_member(Access::GetStatic, color.clone(), None, &[])
            .unwrap();
        let operand = std::slice::from_ref(&value);
        for wrong in [
            MethodRef {
                name: "MISSING".into(),
                ..color.clone()
            },
            MethodRef {
                owner: "other/MapColor".into(),
                ..color.clone()
            },
            MethodRef {
                descriptor: "Ljava/lang/Object;".into(),
                ..color.clone()
            },
            MethodRef {
                descriptor: format!("(){}", color.descriptor),
                ..color.clone()
            },
        ] {
            let wrong = ctx.runtime.host.unknown_host_call(&wrong).unwrap();
            assert!(
                !ctx.runtime
                    .store_opaque_block_property(&setter, &builder, &[wrong])
                    .unwrap()
            );
        }
        for wrong in [
            MethodRef {
                name: "sound".into(),
                ..setter.clone()
            },
            MethodRef {
                owner: "other/Properties".into(),
                ..setter.clone()
            },
            MethodRef {
                descriptor: format!("(Lnet/minecraft/world/item/DyeColor;){BLOCK_PROPERTIES_DESC}"),
                ..setter.clone()
            },
            MethodRef {
                descriptor: format!("(Ljava/util/function/Function;){BLOCK_PROPERTIES_DESC}"),
                ..setter.clone()
            },
        ] {
            assert!(
                !ctx.runtime
                    .store_opaque_block_property(&wrong, &builder, operand)
                    .unwrap()
            );
        }
        for wrong in [
            Value::Ref(None),
            Value::Ref(Some("block/properties/9999".into())),
            Value::Host(HostRef::new(HostKind::JarObject, "example/Properties#1")),
        ] {
            assert!(
                !ctx.runtime
                    .store_opaque_block_property(&setter, &wrong, operand)
                    .unwrap()
            );
        }
        let marker = expect_ref(&builder).unwrap();
        assert_eq!(ctx.host().block_property_builders[marker].unknown_bits(), 0);
        assert_eq!(ctx.host().block_property_builders[marker].uncarried(), 0);
        ctx.runtime.host.block_property_builders.remove(marker);
        let before = ctx.host().unknown_host_call_count();
        let result = ctx
            .call_member(Access::Virtual, setter.clone(), Some(&builder), operand)
            .unwrap();
        assert_eq!(unknown_value_call(&result), Some(setter));
        assert_eq!(ctx.host().unknown_host_call_count(), before + 1);
        assert!(!ctx.host().block_property_builders.contains_key(marker));
    }

    #[test]
    fn fabric_unbounded_predicate_host_routes() {
        let mut session = empty_session();
        let mut ctx = session.enter();
        let method = |owner: &str, name: &str, descriptor: &str| MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        };
        let parse = method(
            fabric_version::PREDICATE,
            "parse",
            "(Ljava/lang/String;)Lnet/fabricmc/loader/api/metadata/version/VersionPredicate;",
        );
        let text = |s: &str| Value::Ref(Some(s.into()));
        let predicate = ctx
            .call_member(Access::Static, parse.clone(), None, &[text("*")])
            .unwrap();
        let Value::Host(ref singleton) = predicate else {
            panic!("no predicate")
        };
        assert_eq!(singleton.class(), Some(fabric_version::ANY_PREDICATE));
        for input in ["", " * ", "* *", "\t*\n", "*  \r *"] {
            let other = ctx
                .call_member(Access::Static, parse.clone(), None, &[text(input)])
                .unwrap();
            let Value::Host(ref h) = other else {
                panic!("{input:?}")
            };
            assert_eq!(singleton.same_object(h), Some(true));
        }
        for (access, owner, desc) in [
            (
                Access::Interface,
                fabric_version::PREDICATE,
                "(Ljava/lang/Object;)Z",
            ),
            (
                Access::Interface,
                "java/util/function/Predicate",
                "(Ljava/lang/Object;)Z",
            ),
            (
                Access::Virtual,
                fabric_version::ANY_PREDICATE,
                "(Ljava/lang/Object;)Z",
            ),
            (
                Access::Virtual,
                fabric_version::ANY_PREDICATE,
                "(Lnet/fabricmc/loader/api/Version;)Z",
            ),
        ] {
            let test = method(owner, "test", desc);
            for v in ["22.1.7", "0", "23.0", "1-alpha+test"] {
                let arg = fabric_version::mod_version("fixture", v).unwrap();
                assert_eq!(
                    ctx.call_member(access, test.clone(), Some(&predicate), &[arg])
                        .unwrap(),
                    Value::Int(1)
                );
            }
            assert_eq!(
                ctx.call_member(access, test, Some(&predicate), &[Value::Ref(None)])
                    .unwrap(),
                Value::Int(1)
            );
        }
        assert_eq!(ctx.host().unknown_host_call_count(), 0);
        for arg in [
            text(">=22"),
            text(">"),
            text("1.x"),
            text("*\t*"),
            text("\u{a0}*"),
            text("* <23"),
            Value::Ref(None),
        ] {
            let n = ctx.host().unknown_host_call_count();
            let unknown = ctx
                .call_member(Access::Static, parse.clone(), None, &[arg])
                .unwrap();
            assert_eq!(unknown_value_call(&unknown), Some(parse.clone()));
            assert_eq!(ctx.host().unknown_host_call_count(), n + 1);
        }
        let test = method(fabric_version::PREDICATE, "test", "(Ljava/lang/Object;)Z");
        let before = ctx.host().unknown_host_call_count();
        let unsupported = ctx
            .call_member(Access::Static, parse.clone(), None, &[text(">=23")])
            .unwrap();
        assert!(matches!(
            ctx.call_member(Access::Interface, test.clone(), Some(&unsupported), &[Value::Ref(None)]),
            Err(NativeError::UnknownValueUsed { ref call }) if call == &parse
        ));
        assert_eq!(ctx.host().unknown_host_call_count(), before + 1);
        let collection = method(
            fabric_version::PREDICATE,
            "parse",
            "(Ljava/util/Collection;)Ljava/util/Collection;",
        );
        let before = ctx.host().unknown_host_call_count();
        let result = ctx
            .call_member(
                Access::Static,
                collection.clone(),
                None,
                &[Value::Ref(None)],
            )
            .unwrap();
        assert_eq!(unknown_value_call(&result), Some(collection));
        assert_eq!(ctx.host().unknown_host_call_count(), before + 1);
        let before = ctx.host().unknown_host_call_count();
        ctx.call_member(Access::Interface, test, Some(&predicate), &[text("22.1.7")])
            .unwrap();
        assert_eq!(ctx.host().unknown_host_call_count(), before + 1);
    }

    fn array_list(name: &str, descriptor: &str) -> MethodRef {
        MethodRef {
            owner: "java/util/ArrayList".into(),
            name: name.into(),
            descriptor: descriptor.into(),
        }
    }

    /// A one-element `ArrayList` the open session builds and holds.
    fn session_list(session: &mut HostSession) -> Value {
        let mut ctx = session.enter();
        let list = ctx.allocate("java/util/ArrayList").unwrap();
        ctx.retain(&list);
        ctx.call_member(
            Access::Constructor,
            array_list("<init>", "()V"),
            Some(&list),
            &[],
        )
        .unwrap();
        ctx.call_member(
            Access::Virtual,
            array_list("add", "(Ljava/lang/Object;)Z"),
            Some(&list),
            &[Value::Ref(Some("x".into()))],
        )
        .unwrap();
        list
    }

    fn opaque(name: &str, descriptor: &str) -> MethodRef {
        MethodRef {
            owner: "probe/Opaque".into(),
            name: name.into(),
            descriptor: descriptor.into(),
        }
    }

    /// A counted call over an `Object[]` whose last slot is `value`, past the walk's edge bound:
    /// the walk saturates (`ALL_UNCERTAIN`) without visiting `value`.
    fn saturate_past<H: Host>(rt: &mut Runtime<'_, H>, value: Value) {
        let mut outer = vec![Value::Ref(None); 5000];
        outer.push(value);
        let outer = rt.new_array_value("[Ljava/lang/Object;", outer);
        rt.taint_counted_reachable(&opaque("fill", "([Ljava/lang/Object;)V"), None, &[outer]);
        assert!(
            rt.fields
                .contains_key(crate::runtime::reachable_taint::ALL_UNCERTAIN),
            "the nested walk saturated"
        );
    }

    /// r14 review B1 (probe P1): a nested run's `STATICS_SCANNED` cache describes its own
    /// statics, not the session's. Taken in, it made the session's next counted call skip the
    /// session's static graph, so a list only a session static holds read as certain after an
    /// opaque call that could have changed it. The control (no nested run) pins the walk.
    #[test]
    fn a_nested_runs_static_walk_does_not_stand_for_the_sessions() {
        for nested in [false, true] {
            let mut session = empty_session();
            let list = session_list(&mut session);
            {
                let runtime = session.runtime.as_deref_mut().unwrap();
                Arc::make_mut(&mut runtime.static_fields)
                    .insert("probe/Holder.ROOT:Ljava/lang/Object;".into(), list.clone());
                assert!(
                    !runtime.collection_uncertain(&list),
                    "a fresh list is certain"
                );
            }
            if nested {
                session
                    .with_host_io(|host| {
                        NativeJar::default()
                            .with_persistent_runtime(host, &[], |rt| {
                                rt.taint_counted_reachable(&opaque("touch", "()V"), None, &[]);
                                Ok(Value::Void)
                            })
                            .unwrap();
                    })
                    .unwrap();
            }
            let runtime = session.runtime.as_deref_mut().unwrap();
            assert!(
                !runtime
                    .fields
                    .contains_key(crate::runtime::reachable_taint::STATICS_SCANNED),
                "nested={nested}: no static-walk cache before the session's own walk"
            );
            runtime.taint_counted_reachable(&opaque("touch", "()V"), None, &[]);
            assert!(
                runtime.collection_uncertain(&list),
                "nested={nested}: a list a session static holds is uncertain after a counted call"
            );
        }
    }

    /// r14 review B1: the merge is an allow-list. Rows of objects the nested runs numbered (at
    /// or past the floor at `with_host_io` entry) and per-collection uncertain marks join; rows
    /// of anything numbered before, and every `<...>` sentinel, including ones no code writes
    /// yet, stay out.
    #[test]
    fn only_what_the_nested_runs_numbered_joins_the_session() {
        let mut session = empty_session();
        // The session has numbered objects 0..5 and arrays 0..3.
        {
            let runtime = session.runtime.as_deref_mut().unwrap();
            runtime.next_object = runtime.next_object.max(5);
            runtime.next_array = runtime.next_array.max(3);
        }
        session
            .with_host_io(|host| {
                let mut heap = host.take_resident_heap();
                for (key, value) in [
                    ("demo/Box#7|demo/Box.value:I", 42),
                    ("demo/Box#2|demo/Box.value:I", 13),
                    ("thread-local|demo/Box#8", 1),
                    ("thread-local|demo/Box#4", 1),
                    ("demo/Box#1|#collectionUncertain", 1),
                    ("<some-later-sentinel>", 1),
                    (crate::runtime::reachable_taint::STATICS_SCANNED, 1),
                ] {
                    heap.fields.insert(key.into(), Value::Int(value));
                }
                heap.arrays.insert(
                    "[I#3".into(),
                    crate::runtime::array_data::ArrayData::from(vec![Value::Int(7)]),
                );
                heap.arrays.insert(
                    "[I#1".into(),
                    crate::runtime::array_data::ArrayData::from(vec![Value::Int(9)]),
                );
                host.store_resident_heap(heap)
            })
            .unwrap()
            .unwrap();
        let runtime = session.runtime.as_deref().unwrap();
        for joined in [
            "demo/Box#7|demo/Box.value:I",
            "thread-local|demo/Box#8",
            "demo/Box#1|#collectionUncertain",
        ] {
            assert!(runtime.fields.contains_key(joined), "{joined} joins");
        }
        for kept_out in [
            "demo/Box#2|demo/Box.value:I",
            "thread-local|demo/Box#4",
            "<some-later-sentinel>",
            crate::runtime::reachable_taint::STATICS_SCANNED,
        ] {
            assert!(
                !runtime.fields.contains_key(kept_out),
                "{kept_out} stays out"
            );
        }
        assert!(
            runtime.arrays.contains_key("[I#3"),
            "the nested run's array joins"
        );
        assert!(
            !runtime.arrays.contains_key("[I#1"),
            "an older array's row stays out"
        );
    }

    /// r14 review M1 and L3 (probes P2, P2b, and lithium's shape), both directions of the
    /// saturation sentinel's exclusion: an array and a list a saturated nested walk never
    /// visited stay uncertain in the session, and a list the session builds afterwards stays
    /// certain.
    #[test]
    fn a_saturated_nested_run_leaves_its_own_values_uncertain_and_the_sessions_certain() {
        let mut session = empty_session();
        let (array, list) = session
            .with_host_io(|host| {
                let mut made = None;
                NativeJar::default()
                    .with_persistent_runtime(host, &[], |rt| {
                        let array = rt.new_array_value("[I", vec![Value::Int(7)]);
                        let list = rt.new_object("java/util/ArrayList");
                        rt.host
                            .invoke_instance(&array_list("<init>", "()V"), &list, &[])
                            .unwrap();
                        let pair = rt.new_array_value(
                            "[Ljava/lang/Object;",
                            vec![array.clone(), list.clone()],
                        );
                        saturate_past(rt, pair);
                        assert!(rt.collection_uncertain(&array));
                        assert!(rt.collection_uncertain(&list));
                        made = Some((array, list));
                        Ok(Value::Void)
                    })
                    .unwrap();
                made.unwrap()
            })
            .unwrap();
        let later = session_list(&mut session);
        let runtime = session.runtime.as_deref().unwrap();
        let Value::Host(handle) = &array else {
            panic!("an array handle: {array:?}");
        };
        assert!(
            runtime.arrays.contains_key(handle.key()),
            "the nested run's array joins the session"
        );
        assert!(
            runtime.collection_uncertain(&array),
            "an array the saturated walk never visited stays uncertain"
        );
        assert!(
            runtime.collection_uncertain(&list),
            "a list the saturated walk never visited stays uncertain"
        );
        assert!(
            !runtime.collection_uncertain(&later),
            "a list the session builds afterwards stays certain"
        );
    }

    /// Realpack-r15: a nested run that writes to a session object (an array's elements, a
    /// field) does not reach the session's copy. The write is dropped, never silently: the
    /// array turns uncertain, so the session's later read of it counts, and the launch counts
    /// the write. A nested write of what the session already holds changes nothing.
    #[test]
    fn a_nested_write_to_a_session_object_is_counted_not_lost() {
        let mut session = empty_session();
        let (array, object) = {
            let runtime = session.runtime.as_deref_mut().unwrap();
            let array = runtime.new_array_value("[I", vec![Value::Int(9)]);
            (array, runtime.new_object("demo/Box"))
        };
        let (Value::Host(array_handle), Value::Host(object_handle)) = (&array, &object) else {
            panic!("handles: {array:?} {object:?}");
        };
        let array_key = array_handle.key().to_owned();
        let field = format!("{}|demo/Box.value:I", object_handle.key());
        session
            .runtime
            .as_deref_mut()
            .unwrap()
            .fields
            .insert(field.clone(), Value::Int(1));
        let nested = |session: &mut HostSession, element: i32, value: i32| {
            let (array_key, field) = (array_key.clone(), field.clone());
            session
                .with_host_io(move |host| {
                    NativeJar::default()
                        .with_persistent_runtime(host, &[], |rt| {
                            rt.arrays.insert(
                                array_key,
                                crate::runtime::array_data::ArrayData::from(vec![Value::Int(element)]),
                            );
                            rt.fields.insert(field, Value::Int(value));
                            Ok(Value::Void)
                        })
                        .unwrap();
                })
                .unwrap();
        };
        // The same values the session holds: nothing to count.
        nested(&mut session, 9, 1);
        let runtime = session.runtime.as_deref_mut().unwrap();
        assert_eq!(runtime.host.unknown_host_call_count(), 0);
        assert!(!runtime.collection_uncertain(&array));
        // New values: the session keeps its copy, and nothing about it is exact any more.
        nested(&mut session, 10, 2);
        let runtime = session.runtime.as_deref_mut().unwrap();
        assert_eq!(
            runtime.host.unknown_host_call_count(),
            1,
            "the nested write is counted"
        );
        assert_eq!(runtime.fields.get(&field), Some(&Value::Int(1)));
        let read = runtime.uncertain_array_load(&array, Ok(Value::Int(9)));
        assert!(
            !matches!(read, Ok(Value::Int(9))),
            "the session's later read of the array is counted, not answered 9: {read:?}"
        );
        assert_eq!(runtime.host.unknown_host_call_count(), 2);
    }

    /// One `Path#toFile` through the session's `with_host_io`, as the sandbox's file branch
    /// makes it.
    fn to_file(session: &mut HostSession, path: &str) {
        session
            .with_host_io(|host| {
                NativeJar::default()
                    .invoke_virtual_with_args(
                        "java/nio/file/Path",
                        "toFile",
                        "()Ljava/io/File;",
                        Value::Host(HostRef::new(HostKind::Path, path)),
                        &[],
                        host,
                    )
                    .unwrap()
            })
            .unwrap();
    }

    /// Realpack-r15 (`with_host_io`'s cost): each `File` a nested run makes keeps a path row
    /// in the session for the whole launch. The runs `with_host_io` makes later are lent none
    /// of those rows, so a call does not cost every `File` made so far.
    #[test]
    fn nested_runs_are_lent_no_session_file_rows() {
        let mut session = empty_session();
        for i in 0..20 {
            to_file(&mut session, &format!("config/f{i}.txt"));
        }
        let files = session
            .runtime
            .as_deref()
            .unwrap()
            .io_paths
            .keys()
            .filter(|key| key.starts_with(FILE_ROW_PREFIX))
            .count();
        assert_eq!(files, 20, "every File's row joined the session");
        let lent = session
            .with_host_io(|host| host.persistent_io_state().0)
            .unwrap();
        assert!(
            !lent.keys().any(|key| key.starts_with(FILE_ROW_PREFIX)),
            "{lent:?}"
        );
        let runtime = session.runtime.as_deref().unwrap();
        assert_eq!(
            runtime
                .io_paths
                .keys()
                .filter(|key| key.starts_with(FILE_ROW_PREFIX))
                .count(),
            20,
            "and stayed after a call that was not lent them"
        );
    }

    /// Realpack-r15: the session's files reach the runs `with_host_io` makes, and come back,
    /// without a copy when those runs write none (`cow_io`).
    #[test]
    fn with_host_io_shares_the_sessions_files() {
        let mut session = empty_session();
        {
            let runtime = session.runtime.as_deref_mut().unwrap();
            runtime
                .io_files
                .insert("/horizon/game/config/a.toml".into(), "a = 1\n".into());
        }
        let before = session.runtime.as_deref().unwrap().io_files.clone();
        let seen = session
            .with_host_io(|host| host.persistent_io_state().1)
            .unwrap();
        to_file(&mut session, "config/a.toml");
        let after = &session.runtime.as_deref().unwrap().io_files;
        assert!(seen.same_table(&before), "the host was handed the table");
        assert!(after.same_table(&before), "and handed it back");
    }

    /// Realpack-r15 review N1: `StdHost::store_persistent_io_state` skips its capacity scan
    /// only for the very tables it already holds. A table the session shares with the host
    /// (after a `with_host_io`) and then writes past the cap is copied by that write, so it is
    /// no longer the host's: the cap must fire on the next hand-over, and on a host clone
    /// written past it and handed back. `fixture_file_model_persistent` checks the cap only on
    /// tables that were never shared.
    #[test]
    fn the_io_cap_fires_on_a_table_written_after_it_was_shared() {
        let over_cap = crate::runtime::MAX_PERSISTENT_IO_ENTRIES + 1;
        let mut session = empty_session();
        // One hand-over, so the session's tables are the host's.
        session.with_host_io(|_| ()).unwrap();
        {
            let runtime = session.runtime.as_deref_mut().unwrap();
            assert!(
                runtime
                    .io_files
                    .same_table(&runtime.host.persistent_io_state().1),
                "the session shares the host's table before writing"
            );
            for i in 0..over_cap {
                runtime
                    .io_files
                    .insert(format!("/horizon/game/f{i}"), String::new());
            }
        }
        let err = session
            .with_host_io(|_| ())
            .expect_err("the cap fires on the session's written table");
        assert!(
            err.to_string().contains(&format!("entries={over_cap} ")),
            "refused for its size: {err}"
        );
        // A clone of the host's table, written past the cap and handed back.
        let runtime = session.runtime.as_deref_mut().unwrap();
        let (paths, mut files, file_bytes, dirs) = runtime.host.persistent_io_state();
        for i in 0..over_cap {
            files.insert(format!("/horizon/game/g{i}"), String::new());
        }
        let err = runtime
            .host
            .store_persistent_io_state(paths, files, file_bytes, dirs)
            .expect_err("the cap fires on a host clone written past it");
        assert!(
            err.to_string().contains(&format!("entries={over_cap} ")),
            "refused for its size: {err}"
        );
    }

    fn bind(
        routes: &mut Routes,
        access: Access,
        owner: &str,
        name: &str,
        descriptor: &str,
    ) -> RouteId {
        routes
            .bind(
                access,
                MethodRef {
                    owner: owner.into(),
                    name: name.into(),
                    descriptor: descriptor.into(),
                },
            )
            .unwrap()
    }

    /// Binds a member twice: the route the session answers from its leaf, and
    /// the same route with the leaf removed, which takes the full instruction.
    fn bind_leaf_and_general(
        routes: &mut Routes,
        access: Access,
        owner: &str,
        name: &str,
        descriptor: &str,
    ) -> (RouteId, RouteId) {
        let leaf = bind(routes, access, owner, name, descriptor);
        let general = bind(routes, access, owner, name, descriptor);
        routes.entries[general.index as usize].fast = None;
        (leaf, general)
    }

    /// The `Identifier` and registry leaves answer exactly what the full
    /// instruction answers, in a fresh session and with a game event firing:
    /// the same value or error, and the same counted calls.
    #[test]
    fn identifier_and_registry_leaves_answer_as_the_instruction_does() {
        let ident = "net/minecraft/resources/Identifier";
        let registry = "net/minecraft/core/Registry";
        let defaulted = "net/minecraft/core/DefaultedRegistry";
        let contains = "(Lnet/minecraft/resources/Identifier;)Z";
        let factory = "(Ljava/lang/String;Ljava/lang/String;)Lnet/minecraft/resources/Identifier;";
        let loader = "net/fabricmc/loader/api/FabricLoader";
        let mut routes = Routes::default();
        let get_instance = bind_leaf_and_general(
            &mut routes,
            Access::Static,
            loader,
            "getInstance",
            "()Lnet/fabricmc/loader/api/FabricLoader;",
        );
        let game_dir = bind_leaf_and_general(
            &mut routes,
            Access::Virtual,
            loader,
            "getGameDir",
            "()Ljava/nio/file/Path;",
        );
        let get_path = bind_leaf_and_general(
            &mut routes,
            Access::Virtual,
            ident,
            "getPath",
            "()Ljava/lang/String;",
        );
        let get_namespace = bind_leaf_and_general(
            &mut routes,
            Access::Virtual,
            ident,
            "getNamespace",
            "()Ljava/lang/String;",
        );
        let to_string = bind_leaf_and_general(
            &mut routes,
            Access::Virtual,
            ident,
            "toString",
            "()Ljava/lang/String;",
        );
        let from_parts = bind_leaf_and_general(
            &mut routes,
            Access::Static,
            ident,
            "fromNamespaceAndPath",
            factory,
        );
        let contains_registry = bind_leaf_and_general(
            &mut routes,
            Access::Virtual,
            registry,
            "containsKey",
            contains,
        );
        // `DefaultedRegistry` is an interface, which is how the bridge binds it.
        let contains_defaulted = bind_leaf_and_general(
            &mut routes,
            Access::Interface,
            defaulted,
            "containsKey",
            contains,
        );
        let stone = Value::Host(HostRef::new(HostKind::Identifier, "minecraft:stone"));
        let text = |s: &str| Value::Ref(Some(s.into()));
        let mut host = StdHost::new();
        let items = host
            .get_static(&MethodRef {
                owner: "net/minecraft/core/registries/BuiltInRegistries".into(),
                name: "ITEM".into(),
                descriptor: "Lnet/minecraft/core/DefaultedRegistry;".into(),
            })
            .unwrap();
        let loader_instance = host
            .invoke(
                &MethodRef {
                    owner: loader.into(),
                    name: "getInstance".into(),
                    descriptor: "()Lnet/fabricmc/loader/api/FabricLoader;".into(),
                },
                &[],
            )
            .unwrap();
        let jar = NativeJar::default();
        with_host_context(&jar, &mut host, &routes, |ctx| {
            // Each case: the leaf's route, the same member without its leaf,
            // the operands, and whether the leaf's shape covers them.
            let cases: [(RouteId, RouteId, Option<Value>, Vec<Value>, bool); 12] = [
                (get_instance.0, get_instance.1, None, vec![], true),
                (
                    game_dir.0,
                    game_dir.1,
                    Some(loader_instance.clone()),
                    vec![],
                    true,
                ),
                (get_path.0, get_path.1, Some(stone.clone()), vec![], true),
                (
                    get_namespace.0,
                    get_namespace.1,
                    Some(stone.clone()),
                    vec![],
                    true,
                ),
                (to_string.0, to_string.1, Some(stone.clone()), vec![], true),
                (
                    from_parts.0,
                    from_parts.1,
                    None,
                    vec![text("minecraft"), text("stone")],
                    true,
                ),
                // A null namespace is the host's exception to answer.
                (
                    from_parts.0,
                    from_parts.1,
                    None,
                    vec![Value::Ref(None), text("stone")],
                    true,
                ),
                // An empty path is not an identifier the host accepts.
                (
                    from_parts.0,
                    from_parts.1,
                    None,
                    vec![text("minecraft"), text("")],
                    true,
                ),
                (
                    contains_registry.0,
                    contains_registry.1,
                    Some(items.clone()),
                    vec![stone.clone()],
                    true,
                ),
                (
                    contains_defaulted.0,
                    contains_defaulted.1,
                    Some(items.clone()),
                    vec![stone.clone()],
                    true,
                ),
                // An argument the leaf does not recognise takes the full instruction.
                (
                    contains_registry.0,
                    contains_registry.1,
                    Some(items.clone()),
                    vec![Value::Int(3)],
                    false,
                ),
                (
                    contains_defaulted.0,
                    contains_defaulted.1,
                    Some(items.clone()),
                    vec![Value::Int(3)],
                    false,
                ),
            ];
            for (leaf, general, receiver, args, covered) in &cases {
                for firing in [false, true] {
                    ctx.set_game_event_firing(firing.then(|| {
                        EventFiring::new(
                            GameEvent::ServerTickEnd,
                            Arc::new(EventFacade::default()),
                            EventContext::default(),
                        )
                    }));
                    let before = ctx.host().unknown_host_call_count();
                    // A covered call runs no interpreter frame.
                    let frame = ctx.runtime.next_frame_id;
                    let direct = format!("{:?}", ctx.call(*leaf, receiver.as_ref(), args));
                    let leaf_frames = ctx.runtime.next_frame_id - frame;
                    let direct_counted = ctx.host().unknown_host_call_count() - before;
                    // The comparison route, the same member with its leaf
                    // removed, always runs one.
                    let before = ctx.host().unknown_host_call_count();
                    let general = format!("{:?}", ctx.call(*general, receiver.as_ref(), args));
                    let general_counted = ctx.host().unknown_host_call_count() - before;
                    assert_eq!(
                        leaf_frames == 0,
                        *covered,
                        "the leaf took a frame, or did not decline ({receiver:?} {args:?})"
                    );
                    assert!(
                        ctx.runtime.next_frame_id > frame,
                        "no instruction frame ran"
                    );
                    assert_eq!(
                        direct, general,
                        "leaf and instruction differ ({receiver:?} {args:?}, firing {firing})"
                    );
                    assert_eq!(
                        direct_counted, general_counted,
                        "counted calls differ ({receiver:?} {args:?})"
                    );
                }
            }
            ctx.set_game_event_firing(None);
            // An uncertain collection anywhere in the host sends every call down
            // the full instruction, which still answers the same.
            let unrelated = ctx.allocate("java/util/IdentityHashMap")?;
            ctx.runtime.mark_collection_uncertain(&unrelated);
            assert!(ctx.runtime.collection_uncertain(&unrelated));
            let direct = ctx.call(get_path.0, Some(&stone), &[])?;
            let general = ctx.call(get_path.1, Some(&stone), &[])?;
            assert_eq!(direct, general);
            Ok(Value::Void)
        })
        .unwrap();
    }

    /// H6 review round 2 (#6): a session replaced mid-run (a route bound late,
    /// `ensure_models_bound` in decaf-hotspot) hands its open streams' tables to the next one.
    #[test]
    fn replaced_session_keeps_open_stream_tables() {
        let routes = Arc::new(Routes::default());
        let mut session = HostSession::new(NativeJar::default(), StdHost::new(), routes.clone());
        {
            let ctx = session.enter();
            ctx.runtime
                .io_stream_paths
                .insert("java/io/FileWriter#7".into(), "config/a.txt".into());
            ctx.runtime
                .io_writers
                .insert("file:config/a.txt".into(), "held".into());
        }
        let (host, streams) = session.finish_keeping_streams().unwrap();
        let mut next = HostSession::new(NativeJar::default(), host, routes);
        assert!(next.enter().runtime.io_writers.is_empty());
        next.adopt_streams(streams);
        let ctx = next.enter();
        assert_eq!(
            ctx.runtime
                .io_stream_paths
                .get("java/io/FileWriter#7")
                .map(String::as_str),
            Some("config/a.txt")
        );
        assert_eq!(
            ctx.runtime
                .io_writers
                .get("file:config/a.txt")
                .map(String::as_str),
            Some("held")
        );
    }

    #[test]
    fn component_builders_keep_real_codec_inputs_by_identity() {
        const TYPE: &str = "net/minecraft/core/component/DataComponentType";
        const BUILDER: &str = "net/minecraft/core/component/DataComponentType$Builder";
        const UUID: &str = "net/minecraft/core/UUIDUtil";
        const CODEC: &str = "Lcom/mojang/serialization/Codec;";
        const STREAM: &str = "Lnet/minecraft/network/codec/StreamCodec;";
        let mut routes = Routes::default();
        let factory = bind(
            &mut routes,
            Access::Static,
            TYPE,
            "builder",
            &format!("()L{BUILDER};"),
        );
        let persistent = bind(
            &mut routes,
            Access::Virtual,
            BUILDER,
            "persistent",
            &format!("({CODEC})L{BUILDER};"),
        );
        let network = bind(
            &mut routes,
            Access::Virtual,
            BUILDER,
            "networkSynchronized",
            &format!("({STREAM})L{BUILDER};"),
        );
        let ignore = bind(
            &mut routes,
            Access::Virtual,
            BUILDER,
            "ignoreSwapAnimation",
            &format!("()L{BUILDER};"),
        );
        let build = bind(
            &mut routes,
            Access::Virtual,
            BUILDER,
            "build",
            &format!("()L{TYPE};"),
        );
        let erased = bind(
            &mut routes,
            Access::Virtual,
            BUILDER,
            "networkSynchronized",
            &format!("(Ljava/lang/Object;)L{BUILDER};"),
        );
        let erased_persistent = bind(
            &mut routes,
            Access::Virtual,
            BUILDER,
            "persistent",
            &format!("(Ljava/lang/Object;)L{BUILDER};"),
        );
        let sibling = bind(
            &mut routes,
            Access::Virtual,
            BUILDER,
            "notASetter",
            &format!("()L{BUILDER};"),
        );
        let bad_desc = bind(
            &mut routes,
            Access::Virtual,
            BUILDER,
            "persistent",
            &format!("(Ljava/lang/String;)L{BUILDER};"),
        );
        let field = bind(&mut routes, Access::GetStatic, UUID, "CODEC", CODEC);
        let block_state = bind(
            &mut routes,
            Access::GetStatic,
            "net/minecraft/world/level/block/state/BlockState",
            "CODEC",
            CODEC,
        );
        let tag = bind(
            &mut routes,
            Access::GetStatic,
            "net/minecraft/nbt/CompoundTag",
            "CODEC",
            CODEC,
        );
        let other = bind(&mut routes, Access::GetStatic, UUID, "STRING_CODEC", CODEC);
        let wire = bind(&mut routes, Access::GetStatic, UUID, "STREAM_CODEC", STREAM);
        let custom = bind(
            &mut routes,
            Access::GetStatic,
            "net/minecraft/world/item/component/CustomData",
            "STREAM_CODEC",
            STREAM,
        );
        let stream = bind(
            &mut routes,
            Access::Interface,
            TYPE,
            "streamCodec",
            &format!("(){STREAM}"),
        );
        let read = bind(
            &mut routes,
            Access::Interface,
            TYPE,
            "codec",
            &format!("(){CODEC}"),
        );
        let mut host = StdHost::with_counted_history();
        let read_member = MethodRef {
            owner: UUID.into(),
            name: "CODEC".into(),
            descriptor: CODEC.into(),
        };
        with_host_context(&NativeJar::default(), &mut host, &routes, |ctx| {
            let compound = ctx.call(tag, None, &[])?;
            assert!(matches!(&compound, Value::Host(h)
                if h.kind() == HostKind::ModelledCodec
                    && h.key() == crate::runtime::host_codec::COMPOUND_TAG_KEY
                    && h.canonical() && ctx.host().is_strongly_reachable_handle(h)));
            assert!(
                !ctx.host().is_strongly_reachable_handle(&HostRef::new(
                    HostKind::ModelledCodec,
                    "codec:1"
                ))
            );
            let single = ctx.call(factory, None, &[])?;
            assert_eq!(
                ctx.call(persistent, Some(&single), std::slice::from_ref(&compound))?,
                single
            );
            let saved = ctx.call(build, Some(&single), &[])?;
            assert_eq!(
                ctx.host().data_component_inputs(&saved),
                Some([Some(&compound), None])
            );
            assert_eq!(ctx.call(read, Some(&saved), &[])?, compound);
            let Some(RegistryDeclaration::Custom { properties, .. }) = ctx
                .host()
                .content_builders
                .component_declaration(jar_object::object_key(&saved).unwrap())
            else {
                panic!("missing CompoundTag declaration");
            };
            assert_eq!(
                properties.get("codec").map(String::as_str),
                Some("net/minecraft/nbt/CompoundTag#CODEC")
            );
            assert!(!properties.contains_key("network"));
            let b = ctx.call(factory, None, &[])?;
            let p = ctx.call(field, None, &[])?;
            let state = ctx.call(block_state, None, &[])?;
            assert_ne!(p, state);
            assert!(matches!(&state, Value::Host(h)
                if h.kind() == HostKind::OpaqueCodec
                    && h.class() == Some("com/mojang/serialization/Codec$2")
                    && h.canonical() && ctx.host().is_strongly_reachable_handle(h)));
            assert_eq!(
                ctx.call(persistent, Some(&b), std::slice::from_ref(&state))?,
                b
            );
            let block_type = ctx.call(build, Some(&b), &[])?;
            let n = ctx.call(wire, None, &[])?;
            assert!(matches!(&p, Value::Host(h)
                if h.kind() == HostKind::OpaqueCodec
                    && h.class() == Some("com/mojang/serialization/Codec$2")));
            assert_eq!(ctx.call(persistent, Some(&b), std::slice::from_ref(&p))?, b);
            assert_eq!(ctx.call(network, Some(&b), std::slice::from_ref(&n))?, b);
            let first = ctx.call(build, Some(&b), &[])?;
            assert_eq!(
                ctx.host().data_component_inputs(&block_type),
                Some([Some(&state), None])
            );
            assert_eq!(ctx.call(read, Some(&block_type), &[])?, state);
            let replacement = ctx.call(other, None, &[])?;
            assert_ne!(p, replacement);
            assert_eq!(
                ctx.call(persistent, Some(&b), std::slice::from_ref(&replacement))?,
                b
            );
            assert_eq!(ctx.call(ignore, Some(&b), &[])?, b);
            let custom_stream = ctx.call(custom, None, &[])?;
            assert!(matches!(&custom_stream, Value::Host(h)
                if h.kind() == HostKind::OpaqueCodec && h.canonical()
                    && h.declared_types().contains(&"net/minecraft/network/codec/StreamCodec")
                    && ctx.host().is_strongly_reachable_handle(h)));
            assert_eq!(
                ctx.call(network, Some(&b), std::slice::from_ref(&custom_stream))?,
                b
            );
            let second = ctx.call(build, Some(&b), &[])?;
            assert_eq!(ctx.call(stream, Some(&first), &[])?, n);
            assert_eq!(ctx.call(stream, Some(&second), &[])?, custom_stream);
            assert_ne!(first, second);
            let original = Some([Some(&p), Some(&n)]);
            let replaced = Some([Some(&replacement), Some(&custom_stream)]);
            assert_eq!(ctx.host().data_component_inputs(&first), original);
            assert_eq!(ctx.host().data_component_inputs(&second), replaced);
            assert_eq!(ctx.call(read, Some(&first), &[])?, p);
            assert_eq!(ctx.call(read, Some(&second), &[])?, replacement);
            assert_eq!(ctx.host().unknown_host_call_count(), 0);
            let marker = jar_object::object_key(&second).unwrap();
            let Some(RegistryDeclaration::Custom { kind, properties }) =
                ctx.host().content_builders.component_declaration(marker)
            else {
                panic!("expected typed data component");
            };
            assert_eq!(kind, "data_component");
            for flag in ["persistent", "network", "ignore_swap_animation"] {
                assert_eq!(properties.get(flag).map(String::as_str), Some("true"));
            }
            let wrong = ctx.call_keeping_placeholder(sibling, Some(&b), &[])?;
            assert!(is_unknown_value(&wrong));
            let bad = Value::Ref(Some("bad".into()));
            let wrong = ctx.call_keeping_placeholder(bad_desc, Some(&b), &[bad])?;
            assert!(is_unknown_value(&wrong));
            assert_eq!(ctx.host().unknown_host_call_count(), 2);
            assert_eq!(ctx.host().data_component_inputs(&b), replaced);
            // Counted, and still `return this`.
            let counted = ctx.call_keeping_placeholder(persistent, Some(&b), &[wrong])?;
            assert_eq!(counted, b);
            assert_eq!(ctx.host().unknown_host_call_count(), 3);
            let uncertain = ctx.call(build, Some(&b), &[])?;
            for value in [&b, &uncertain] {
                assert_eq!(
                    ctx.host().data_component_inputs(value),
                    Some([None, Some(&custom_stream)])
                );
            }
            assert!(is_unknown_value(&ctx.call_keeping_placeholder(
                read,
                Some(&uncertain),
                &[]
            )?));
            assert_eq!(ctx.host().unknown_host_call_count(), 4);
            assert_eq!(
                ctx.call(persistent, Some(&b), std::slice::from_ref(&replacement))?,
                b
            );
            assert_eq!(ctx.host().data_component_inputs(&b), replaced);
            let null = Value::Ref(None);
            assert_eq!(
                ctx.call(persistent, Some(&b), std::slice::from_ref(&null))?,
                b
            );
            assert_eq!(
                ctx.host().data_component_inputs(&b),
                Some([None, Some(&custom_stream)])
            );
            let cleared = ctx.call(build, Some(&b), &[])?;
            let Some(RegistryDeclaration::Custom { properties, .. }) = ctx.host().content_builders.component_declaration(jar_object::object_key(&cleared).unwrap()) else { panic!() };
            assert!(!properties.contains_key("persistent") && !properties.contains_key("codec"));
            assert!(is_unknown_value(&ctx.call_keeping_placeholder(
                erased_persistent, Some(&b), std::slice::from_ref(&null)
            )?));
            let erased_result = ctx.call_keeping_placeholder(erased, Some(&b), std::slice::from_ref(&null))?;
            assert!(is_unknown_value(&erased_result));
            assert_eq!(ctx.call(network, Some(&b), &[null])?, b);
            let fresh = ctx.call(factory, None, &[])?;
            for empty in [&b, &fresh] {
                assert!(matches!(ctx.call(build, Some(empty), &[]),
                    Err(NativeError::UncaughtException {class, message:Some(message), ..})
                    if class == "java/lang/NullPointerException" && message == "Missing Codec for component"));
            }
            let start = ctx.host().unknown_host_call_count();
            ctx.call_keeping_placeholder(persistent, Some(&fresh), &[erased_result])?;
            assert!(is_unknown_value(&ctx.call_keeping_placeholder(build,Some(&fresh),&[])?));
            assert_eq!(ctx.host().unknown_host_call_count(),start+2);
            // DFU's `listOf` ends in `new ListCodec`, so `build` has the codec it needs. What the
            // codec is stays unknown, and a null or an unknown one after it is no such codec.
            let source = |name: &str, desc: &str| {
                unknown_value(&MethodRef {
                    owner: "com/mojang/serialization/Codec".into(),
                    name: name.into(),
                    descriptor: desc.into(),
                })
            };
            let list = source("listOf", &format!("(){CODEC}"));
            assert_eq!(ctx.call_keeping_placeholder(persistent, Some(&fresh), std::slice::from_ref(&list))?, fresh);
            let listed = ctx.call(build, Some(&fresh), &[])?;
            assert!(!is_unknown_value(&listed));
            assert_eq!(ctx.host().data_component_inputs(&listed), Some([None, None]));
            assert!(is_unknown_value(&ctx.call_keeping_placeholder(read, Some(&listed), &[])?));
            for other in [source("fieldOf", &format!("(){CODEC}")), source("listOf", "()Ljava/lang/Object;"), unknown_value(&read_member)] {
                assert_eq!(ctx.call_keeping_placeholder(persistent, Some(&fresh), &[other])?, fresh);
                assert!(is_unknown_value(&ctx.call_keeping_placeholder(build,Some(&fresh),&[])?));
            }
            ctx.call_keeping_placeholder(persistent, Some(&fresh), std::slice::from_ref(&list))?;
            assert_eq!(ctx.call(persistent, Some(&fresh), &[Value::Ref(None)])?, fresh);
            assert!(ctx.call(build, Some(&fresh), &[]).is_err());
            assert_eq!(ctx.host().data_component_inputs(&b), Some([None, None]));
            assert_eq!(ctx.host().data_component_inputs(&first), original);
            assert_eq!(ctx.host().data_component_inputs(&second), replaced);
            Ok(Value::Void)
        })
        .unwrap();
    }

    /// The setters answer their receiver for an unknown codec only while no Mixin is on the builder.
    #[test]
    fn a_counted_component_codec_answers_its_builder_unless_a_mixin_is_on_it() {
        const TYPE: &str = "net/minecraft/core/component/DataComponentType";
        const BUILDER: &str = "net/minecraft/core/component/DataComponentType$Builder";
        for (target, answered) in [(BLOCK_PROPERTIES_CLASS, true), (BUILDER, false)] {
            let mixin = mixin_class_bytes("demo/mixin/Extras", target);
            let jar = jar_from_entries(&[
                ("demo/mixin/Extras.class", &mixin),
                (
                    "demo.mixins.json",
                    br#"{"package":"demo.mixin","mixins":["Extras"]}"#,
                ),
                (
                    "fabric.mod.json",
                    br#"{"schemaVersion":1,"id":"demo","version":"1.0","mixins":["demo.mixins.json"]}"#,
                ),
            ]);
            let mut session = HostSession::new(jar, StdHost::new(), Arc::new(Routes::default()));
            let mut ctx = session.enter();
            assert!(ctx.runtime.has_mixin_for_target(target));
            let member = |owner: &str, name: &str, descriptor: String| MethodRef {
                owner: owner.into(),
                name: name.into(),
                descriptor,
            };
            let builder = ctx
                .call_member(
                    Access::Static,
                    member(TYPE, "builder", format!("()L{BUILDER};")),
                    None,
                    &[],
                )
                .unwrap();
            for (at, (name, codec)) in [
                ("persistent", "com/mojang/serialization/Codec"),
                (
                    "networkSynchronized",
                    "net/minecraft/network/codec/StreamCodec",
                ),
            ]
            .into_iter()
            .enumerate()
            {
                let setter = member(BUILDER, name, format!("(L{codec};)L{BUILDER};"));
                let unknown = unknown_value(&member("demo/Host", "codec", format!("()L{codec};")));
                let result = ctx
                    .call_member(Access::Virtual, setter.clone(), Some(&builder), &[unknown])
                    .unwrap();
                if answered {
                    assert_eq!(result, builder);
                } else {
                    assert_eq!(unknown_value_call(&result), Some(setter));
                }
                assert_eq!(ctx.host().unknown_host_call_count(), at + 1);
            }
        }
    }

    #[test]
    fn unrelated_uncertainty_keeps_direct_dispatch_and_matching_counts() {
        let spec = "net/neoforged/neoforge/common/ModConfigSpec";
        let builder = format!("{spec}$Builder");
        let mut routes = Routes::default();
        let new = bind(&mut routes, Access::Constructor, &builder, "<init>", "()V");
        let build = bind(
            &mut routes,
            Access::Virtual,
            &builder,
            "build",
            &format!("()L{spec};"),
        );
        let fast = bind(&mut routes, Access::Virtual, spec, "isLoaded", "()Z");
        let general = bind(&mut routes, Access::Virtual, spec, "isLoaded", "()Z");
        routes.entries[general.index as usize].fast = None;
        with_host_context(&NativeJar::default(), &mut StdHost::new(), &routes, |ctx| {
            let builder = ctx.call(new, None, &[])?;
            let spec = ctx.call(build, Some(&builder), &[])?;
            let unrelated = ctx.allocate("java/util/IdentityHashMap")?;
            ctx.runtime.mark_collection_uncertain(&unrelated);
            assert!(ctx.runtime.collection_uncertain(&unrelated));
            let frame = ctx.runtime.next_frame_id;
            let direct = ctx.call(fast, Some(&spec), &[])?;
            assert_eq!(ctx.runtime.next_frame_id, frame);
            assert_eq!(ctx.call(general, Some(&spec), &[])?, direct);
            assert!(ctx.runtime.next_frame_id > frame);
            assert_eq!(ctx.host().unknown_host_call_count(), 0);
            // Directly tainting the receiver must still take the counted path.
            ctx.runtime.mark_collection_uncertain(&spec);
            let counted = ctx.call(fast, Some(&spec), &[])?;
            assert_eq!(ctx.host().unknown_host_call_count(), 1);
            assert_eq!(ctx.call(general, Some(&spec), &[])?, counted);
            assert_eq!(ctx.host().unknown_host_call_count(), 2);
            Ok(Value::Void)
        })
        .unwrap();
    }

    #[test]
    fn config_constructor_define_build_and_read_share_the_heap() {
        let spec = "net/neoforged/neoforge/common/ModConfigSpec";
        let builder = format!("{spec}$Builder");
        let mut routes = Routes::default();
        let new = bind(&mut routes, Access::Constructor, &builder, "<init>", "()V");
        let comment = bind(
            &mut routes,
            Access::Virtual,
            &builder,
            "comment",
            &format!("(Ljava/lang/String;)L{builder};"),
        );
        let define = bind(
            &mut routes,
            Access::Virtual,
            &builder,
            "define",
            &format!("(Ljava/lang/String;Z)L{spec}$BooleanValue;"),
        );
        let build = bind(
            &mut routes,
            Access::Virtual,
            &builder,
            "build",
            &format!("()L{spec};"),
        );
        let default = bind(
            &mut routes,
            Access::Virtual,
            &format!("{spec}$ConfigValue"),
            "getDefault",
            "()Ljava/lang/Object;",
        );
        let get = bind(
            &mut routes,
            Access::Virtual,
            &format!("{spec}$BooleanValue"),
            "getAsBoolean",
            "()Z",
        );
        let loaded = bind(&mut routes, Access::Virtual, spec, "isLoaded", "()Z");
        let mut host = StdHost::new();
        let jar = NativeJar::default();
        let value = with_host_context(&jar, &mut host, &routes, |ctx| {
            let builder = ctx.call(new, None, &[])?;
            assert_eq!(ctx.call(comment, Some(&builder), &[Value::Ref(Some("Map options".into()))])?, builder);
            let value = ctx.call(define, Some(&builder), &[Value::Ref(Some("showMap".into())), Value::Int(1)])?;
            assert!(matches!(ctx.call(get, Some(&value), &[]), Err(NativeError::UncaughtException { class, .. }) if class == "java/lang/NullPointerException"));
            let spec = ctx.call(build, Some(&builder), &[])?;
            assert_eq!(ctx.call(loaded, Some(&spec), &[])?, Value::Int(0));
            assert!(matches!(ctx.call(get, Some(&value), &[]), Err(NativeError::UncaughtException { class, .. }) if class == "java/lang/IllegalStateException"));
            assert_eq!(ctx.call(default, Some(&value), &[])?, Value::Boxed(Boxed::Boolean(true)));
            Ok(value)
        }).unwrap();
        // A later interpreter call sees what the external engine built.
        assert_eq!(
            jar.invoke_virtual_with_args(
                &format!("{spec}$ConfigValue"),
                "getDefault",
                "()Ljava/lang/Object;",
                value,
                &[],
                &mut host
            )
            .unwrap(),
            Value::Boxed(Boxed::Boolean(true))
        );
        assert_eq!(host.unknown_host_call_count(), 0);
    }

    #[test]
    fn neoforge_listener_keeps_its_constructor_field_until_the_game_posts() {
        let jar =
            NativeJar::from_bytes(crate::runtime::neoforge_bus::fixture_tests::fixture_jar_bytes()).unwrap();
        let mut host = jar.seed_host(StdHost::new().with_environment_type("SERVER"));
        let mut routes = Routes::default();
        let new = bind(
            &mut routes,
            Access::Constructor,
            "demo/TickConsumer",
            "<init>",
            "(Ljava/lang/String;)V",
        );
        let register = bind(
            &mut routes,
            Access::Interface,
            "net/neoforged/bus/api/IEventBus",
            "addListener",
            "(Ljava/util/function/Consumer;)V",
        );
        with_host_context(&jar, &mut host, &routes, |ctx| {
            for name in ["first", "second"] {
                let consumer = ctx.call(new, None, &[Value::Ref(Some(name.into()))])?;
                ctx.call(
                    register,
                    Some(&crate::runtime::neoforge_bus::game_bus()),
                    &[consumer],
                )?;
            }
            Ok(Value::Void)
        })
        .unwrap();
        let listeners = host.game_listeners(&jar, true).listeners;
        assert_eq!(listeners.len(), 2);
        let mut firing = EventFiring::new(
            GameEvent::ServerTickEnd,
            Arc::new(EventFacade::default()),
            EventContext::default(),
        );
        for listener in listeners {
            assert_eq!(listener.event, GameEvent::ServerTickEnd);
            assert!(
                jar.run_game_listener(
                    &listener,
                    &mut firing,
                    &mut host,
                    &ExecutionBudget::UNBOUNDED
                )
                .unwrap()
                .ran
            );
        }
        assert_eq!(
            host.take_stdout().lines().collect::<Vec<_>>(),
            ["first", "second"]
        );
        assert_eq!(host.unknown_host_call_count(), 0);
    }

    /// Re-measured for #705. Before it, the interpreter answered a missing
    /// array-returning method with the counted neutral `[I` placeholder and the
    /// route returned that value. On `main` the same interpreter call answers an
    /// `UnknownValue` (still counted once), and the route refuses it rather than
    /// hand the placeholder to Java. A primitive result keeps the counted
    /// neutral answer on both paths.
    #[test]
    fn unknown_results_and_strict_error_use_the_hosts_policy() {
        let jar = NativeJar::default();
        let mut routes = Routes::default();
        let missing = MethodRef {
            owner: "example/Missing".into(),
            name: "lookup".into(),
            descriptor: "()[I".into(),
        };
        let scalar = MethodRef {
            descriptor: "()I".into(),
            ..missing.clone()
        };
        let call = routes.bind(Access::Static, missing.clone()).unwrap();
        let scalar_call = routes.bind(Access::Static, scalar.clone()).unwrap();
        let mut host = StdHost::new();
        let mut control = StdHost::new();
        let invoke = |r: &MethodRef, host: &mut StdHost| {
            jar.invoke_static_site_with_args(&r.owner, &r.name, &r.descriptor, &[], host)
        };
        let expected = invoke(&missing, &mut control).unwrap();
        assert_eq!(unknown_value_call(&expected).as_ref(), Some(&missing));
        let expected_scalar = invoke(&scalar, &mut control).unwrap();
        let result = with_host_context(&jar, &mut host, &routes, |ctx| {
            let refused = ctx.call(call, None, &[]);
            assert!(
                matches!(&refused, Err(NativeError::UnknownValueUsed { call }) if *call == missing),
                "{refused:?}"
            );
            assert!(matches!(
                classify(refused.unwrap_err()),
                Failure::Refuse(NativeError::UnknownValueUsed { .. })
            ));
            ctx.call(scalar_call, None, &[])
        })
        .unwrap();
        assert_eq!(result, expected_scalar);
        assert_eq!(result, Value::Int(0));
        assert_eq!(host.unknown_host_calls(), control.unknown_host_calls());
        assert_eq!(host.unknown_host_call_count(), 2);
        host.set_strict_unknown_host_calls(true);
        assert!(
            matches!(with_host_context(&jar, &mut host, &routes, |ctx| ctx.call(call, None, &[])), Err(NativeError::UnknownHostCall(r)) if r == missing)
        );
        assert_eq!(host.unknown_host_call_count(), 3);
    }

    /// H2's placeholder redesign: `call_keeping_placeholder` answers the same counted
    /// reference call with the interpreter's own placeholder, naming the call, where
    /// `call` refuses it. It counts exactly what `call` and the interpreter count, and
    /// it still refuses a placeholder receiver before anything runs.
    #[test]
    fn keeping_a_placeholder_answers_it_and_counts_the_same() {
        let jar = NativeJar::default();
        let mut routes = Routes::default();
        let missing = MethodRef {
            owner: "example/Missing".into(),
            name: "lookup".into(),
            descriptor: "()Ljava/util/List;".into(),
        };
        let size = MethodRef {
            owner: "example/Missing".into(),
            name: "size".into(),
            descriptor: "()I".into(),
        };
        let call = routes.bind(Access::Static, missing.clone()).unwrap();
        let on_it = routes.bind(Access::Virtual, size).unwrap();
        let mut host = StdHost::new();
        let mut control = StdHost::new();
        let expected = jar
            .invoke_static_site_with_args(
                &missing.owner,
                &missing.name,
                &missing.descriptor,
                &[],
                &mut control,
            )
            .unwrap();
        assert_eq!(unknown_value_call(&expected).as_ref(), Some(&missing));
        let (kept, refused) = {
            let mut kept = None;
            let mut refused = None;
            with_host_context(&jar, &mut host, &routes, |ctx| {
                let value = ctx.call_keeping_placeholder(call, None, &[])?;
                refused = Some(ctx.call_keeping_placeholder(on_it, Some(&value), &[]));
                kept = Some(value);
                Ok(Value::Void)
            })
            .unwrap();
            (kept.unwrap(), refused.unwrap())
        };
        assert_eq!(kept, expected);
        assert!(
            matches!(&refused, Err(NativeError::UnknownValueUsed { call }) if *call == missing),
            "{refused:?}"
        );
        assert_eq!(host.unknown_host_calls(), control.unknown_host_calls());
        assert_eq!(host.unknown_host_call_count(), 1);
    }

    /// #705: every use of a counted placeholder is refused. A route's receiver is
    /// refused before either path runs, as `invoke*`/`getfield` refuse it, with
    /// nothing further counted and the error naming the producing call. An
    /// argument reaches a host model only on the general route, which decides.
    #[test]
    fn unknown_value_operands_are_refused_on_direct_and_general_routes() {
        let spec = "net/neoforged/neoforge/common/ModConfigSpec";
        let shape = format!("L{};", voxel_shape::VOXEL_SHAPE);
        let mut routes = Routes::default();
        let fast = bind(&mut routes, Access::Virtual, spec, "isLoaded", "()Z");
        let general = bind(&mut routes, Access::Virtual, spec, "isLoaded", "()Z");
        routes.entries[general.index as usize].fast = None;
        let field = bind(&mut routes, Access::GetField, spec, "loaded", "Z");
        let init = bind(&mut routes, Access::Constructor, spec, "<init>", "()V");
        let or_fast = bind(
            &mut routes,
            Access::Static,
            voxel_shape::SHAPES,
            "or",
            voxel_shape::OR_ARRAY_DESC,
        );
        let or_general = bind(
            &mut routes,
            Access::Static,
            voxel_shape::SHAPES,
            "or",
            voxel_shape::OR_ARRAY_DESC,
        );
        routes.entries[or_general.index as usize].fast = None;
        let source = MethodRef {
            owner: "example/Source".into(),
            name: "spec".into(),
            descriptor: format!("()L{spec};"),
        };
        let mut host = StdHost::new();
        with_host_context(&NativeJar::default(), &mut host, &routes, |ctx| {
            let unknown = ctx.runtime.host.unknown_host_call(&source)?;
            assert_eq!(unknown_value_call(&unknown).as_ref(), Some(&source));
            let counted = ctx.host().unknown_host_call_count();
            let refused = |result: Result<Value, NativeError>| {
                matches!(result, Err(NativeError::UnknownValueUsed { ref call }) if *call == source)
            };
            for route in [fast, general, field, init] {
                assert!(refused(ctx.call(route, Some(&unknown), &[])), "{route:?}");
            }
            assert_eq!(ctx.host().unknown_host_call_count(), counted);
            // `Shapes.or` with an unknown shape (first, or inside the array). The
            // interpreter's own helper holds no geometry for it, so it counts
            // `Shapes.or` and answers that call's unknown value instead of refusing
            // the operand. Either way nothing is answered. The direct route must do
            // exactly what the general route does: one count each, result refused.
            let or_call = MethodRef {
                owner: voxel_shape::SHAPES.into(),
                name: "or".into(),
                descriptor: voxel_shape::OR_ARRAY_DESC.into(),
            };
            let first = ctx.array(&format!("[{shape}"), vec![voxel_shape::block_shape()])?;
            let inner = ctx.array(&format!("[{shape}"), vec![unknown.clone()])?;
            for operands in [
                [unknown.clone(), first],
                [voxel_shape::block_shape(), inner],
            ] {
                for route in [or_fast, or_general] {
                    let before = ctx.host().unknown_host_call_count();
                    let result = ctx.call(route, None, &operands);
                    assert!(
                        matches!(&result, Err(NativeError::UnknownValueUsed { call }) if *call == or_call),
                        "{route:?}: {result:?}"
                    );
                    assert_eq!(ctx.host().unknown_host_call_count(), before + 1);
                }
            }
            assert_eq!(ctx.host().unknown_host_call_count(), counted + 4);
            Ok(Value::Void)
        })
        .unwrap();
    }

    /// #718: a direct model that counts must taint what the counted call could
    /// reach, exactly as the instruction does. `Shapes.or` over a shape with no
    /// geometry counts, so a list held in a static becomes uncertain on both
    /// routes, and both refuse the counted result (#705).
    #[test]
    fn counted_direct_model_taints_what_the_general_route_taints() {
        let shape = format!("L{};", voxel_shape::VOXEL_SHAPE);
        let or = MethodRef {
            owner: voxel_shape::SHAPES.into(),
            name: "or".into(),
            descriptor: voxel_shape::OR_ARRAY_DESC.into(),
        };
        let observe = |direct: bool| {
            let mut routes = Routes::default();
            let new_list = bind(
                &mut routes,
                Access::Constructor,
                "java/util/ArrayList",
                "<init>",
                "()V",
            );
            let union = routes.bind(Access::Static, or.clone()).unwrap();
            if !direct {
                routes.entries[union.index as usize].fast = None;
            }
            let mut host = StdHost::new();
            let mut observed = None;
            with_host_context(&NativeJar::default(), &mut host, &routes, |ctx| {
                let list = ctx.call(new_list, None, &[])?;
                let key = Runtime::<StdHost>::static_field_key(&MethodRef {
                    owner: "example/Holder".into(),
                    name: "list".into(),
                    descriptor: "Ljava/util/List;".into(),
                });
                Arc::make_mut(&mut ctx.runtime.static_fields).insert(key, list.clone());
                assert!(!ctx.runtime.collection_uncertain(&list));
                let unmodelled = Value::Host(HostRef::new(HostKind::VoxelShape, "unmodelled"));
                let rest = ctx.array(&format!("[{shape}"), vec![voxel_shape::block_shape()])?;
                let frame = ctx.runtime.next_frame_id;
                let result = ctx.call(union, None, &[unmodelled, rest]);
                assert!(
                    matches!(&result, Err(NativeError::UnknownValueUsed { call }) if *call == or),
                    "{result:?}"
                );
                // The direct route still answers without running a frame.
                assert_eq!(ctx.runtime.next_frame_id == frame, direct);
                observed = Some((
                    ctx.runtime.collection_uncertain(&list),
                    ctx.host().unknown_host_calls(),
                ));
                Ok(Value::Void)
            })
            .unwrap();
            observed.unwrap()
        };
        let general = observe(false);
        assert!(general.0, "the instruction taints the static list");
        assert_eq!(
            general.1,
            [(format!("{}#{}{}", or.owner, or.name, or.descriptor), 1)]
        );
        assert_eq!(observe(true), general);
    }

    fn minimal_class_bytes(name: &str) -> Vec<u8> {
        fn utf8(out: &mut Vec<u8>, value: &str) {
            out.push(1);
            out.extend_from_slice(&(value.len() as u16).to_be_bytes());
            out.extend_from_slice(value.as_bytes());
        }
        let mut out = vec![0xCA, 0xFE, 0xBA, 0xBE, 0, 0, 0, 52];
        out.extend_from_slice(&5u16.to_be_bytes());
        utf8(&mut out, name); // 1
        out.extend_from_slice(&[7, 0, 1]); // 2: Class 1
        utf8(&mut out, "java/lang/Object"); // 3
        out.extend_from_slice(&[7, 0, 3]); // 4: Class 3
        out.extend_from_slice(&[0, 0x21, 0, 2, 0, 4, 0, 0, 0, 0, 0, 0, 0, 0]);
        out
    }

    /// Minimal `@Mixin(value = { Target.class })` class file with RuntimeInvisibleAnnotations.
    pub(super) fn mixin_class_bytes(name: &str, target_internal: &str) -> Vec<u8> {
        fn utf8(out: &mut Vec<u8>, value: &str) {
            out.push(1);
            out.extend_from_slice(&(value.len() as u16).to_be_bytes());
            out.extend_from_slice(value.as_bytes());
        }
        let target_desc = format!("L{target_internal};");
        let mut out = vec![0xCA, 0xFE, 0xBA, 0xBE, 0, 0, 0, 52];
        out.extend_from_slice(&9u16.to_be_bytes());
        utf8(&mut out, name); // 1
        out.extend_from_slice(&[7, 0, 1]); // 2: Class 1
        utf8(&mut out, "java/lang/Object"); // 3
        out.extend_from_slice(&[7, 0, 3]); // 4: Class 3
        utf8(&mut out, "RuntimeInvisibleAnnotations"); // 5
        utf8(&mut out, "Lorg/spongepowered/asm/mixin/Mixin;"); // 6
        utf8(&mut out, "value"); // 7
        utf8(&mut out, &target_desc); // 8
        // access, this, super, interfaces=0, fields=0, methods=0, attrs=1
        out.extend_from_slice(&[0, 0x21, 0, 2, 0, 4, 0, 0, 0, 0, 0, 0, 0, 1]);
        // RuntimeInvisibleAnnotations: 1 annotation { type=#6, 1 pair: #7 -> array[1] of class(#8) }
        let attr = [
            0, 1, // num_annotations = 1
            0, 6, // type_index = #6
            0, 1, // num_element_value_pairs = 1
            0, 7, // element_name_index = #7 ("value")
            b'[', 0, 1, // array of 1 element
            b'c', 0, 8, // class_info_index = #8
        ];
        out.extend_from_slice(&5u16.to_be_bytes());
        out.extend_from_slice(&(attr.len() as u32).to_be_bytes());
        out.extend_from_slice(&attr);
        out
    }

    // A configured, CLASS-retained @Mixin with an @Inject(method=...,
    // at=@At("RETURN")). Only the owner and method vary between fixtures.
    fn state_injection(target: &str, selector: &str) -> Vec<u8> {
        let mut out = mixin_class_bytes("demo/mixin/Extras", target);
        let attributes = out.split_off(out.len() - 22);
        out.truncate(out.len() - 2); // replace methods_count
        let header = out.split_off(out.len() - 10);
        out[8..10].copy_from_slice(&19u16.to_be_bytes());
        for text in [
            "intercept",
            "(Lorg/spongepowered/asm/mixin/injection/callback/CallbackInfo;)V",
            "Code",
            "RuntimeVisibleAnnotations",
            "Lorg/spongepowered/asm/mixin/injection/Inject;",
            "method",
            selector,
            "at",
            "Lorg/spongepowered/asm/mixin/injection/At;",
            "RETURN",
        ] {
            out.push(1);
            out.extend_from_slice(&(text.len() as u16).to_be_bytes());
            out.extend_from_slice(text.as_bytes());
        }
        out.extend(header);
        out.extend([
            0, 1, 0, 2, 0, 9, 0, 10, 0, 2, 0, 11, 0, 0, 0, 13, 0, 0, 0, 2, 0, 0, 0, 1, 0xb1, 0, 0,
            0, 0,
        ]);
        let tag = [
            0, 1, 0, 13, 0, 2, 0, 14, b'[', 0, 1, b's', 0, 15, 0, 16, b'[', 0, 1, b'@', 0, 17, 0,
            1, 0, 7, b's', 0, 18,
        ];
        out.extend([0, 12, 0, 0, 0, tag.len() as u8]);
        out.extend(tag);
        out.extend(attributes);
        out
    }

    #[test]
    #[ignore = "requires the pinned 26.3.4 DECAF_SNOW_REAL_MAGIC_JAR"]
    fn verified_block_selected_return_guard_still_counts() {
        let path = std::env::var_os("DECAF_SNOW_REAL_MAGIC_JAR").unwrap();
        let mut zip = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
        let mut read = |name: &str| {
            let mut buf = Vec::new();
            std::io::Read::read_to_end(&mut zip.by_name(name).unwrap(), &mut buf).unwrap();
            buf
        };
        let mixin = "snownee/snow/mixin/BlockMixin.class";
        let variant = "snownee/snow/block/SnowVariant.class";
        let jar = jar_from_entries(&[
            (mixin, &read(mixin)),
            (variant, &read(variant)),
            (
                "demo.mixins.json",
                br#"{"package":"snownee.snow.mixin","mixins":["BlockMixin"]}"#,
            ),
            (
                "fabric.mod.json",
                br#"{"schemaVersion":1,"id":"demo","version":"1.0","mixins":["demo.mixins.json"]}"#,
            ),
        ]);
        let mut session = HostSession::new(
            jar,
            StdHost::with_counted_history(),
            Arc::new(Routes::default()),
        );
        let mut ctx = session.enter();
        let ctor = block_member(
            BLOCK_CLASS,
            "<init>",
            &format!("({BLOCK_PROPERTIES_DESC})V"),
        );
        let hooks = ctx.block_hooks(&ctor, &[]).unwrap();
        assert!(hooks.register && !hooks.graph);
        assert_eq!(ctx.host().unknown_host_call_count(), 1);
        assert_eq!(hooks.conditional_property.as_deref(), Some("layers"));
    }

    #[test]
    #[ignore = "requires the pinned Snow Real Magic, Puzzles Lib and Open Parties and Claims jars"]
    fn verified_block_reflection_preserves_only_the_guarded_write() {
        use std::io::Read;
        let root = std::path::PathBuf::from(std::env::var_os("DECAF_BLOCK_CACHE_JARS").unwrap());
        let mut entries = Vec::new();
        for (jar, classes) in [
            (
                "SnowRealMagic-mc26.3-Fabric-26.3.4.jar",
                &[
                    "snownee/snow/mixin/BlockMixin",
                    "snownee/snow/block/SnowVariant",
                ][..],
            ),
            (
                "puzzleslib-v26.3.19-mc26.3.x+fabric.jar",
                &[
                    "fuzs/puzzleslib/fabric/mixin/BlockFabricMixin",
                    "fuzs/puzzleslib/fabric/api/event/v1/FabricLevelEvents",
                    "fuzs/puzzleslib/fabric/api/event/v1/core/FabricEventFactory",
                ][..],
            ),
            (
                "open-parties-and-claims-fabric-26.3-0.34.1.jar",
                &[
                    "xaero/pac/common/mixin/MixinFabricBlock",
                    "xaero/pac/common/server/core/ServerCore",
                    "xaero/pac/common/reflect/Reflection",
                ][..],
            ),
        ] {
            let mut zip =
                zip::ZipArchive::new(std::fs::File::open(root.join(jar)).unwrap()).unwrap();
            for class in classes {
                let name = format!("{class}.class");
                let mut buf = Vec::new();
                zip.by_name(&name).unwrap().read_to_end(&mut buf).unwrap();
                entries.push((name, buf));
            }
        }
        let configs = [
            (
                "snow.json",
                r#"{"package":"snownee.snow.mixin","mixins":["BlockMixin"]}"#,
            ),
            (
                "puzzles.json",
                r#"{"package":"fuzs.puzzleslib.fabric.mixin","mixins":["BlockFabricMixin"]}"#,
            ),
            (
                "claims.json",
                r#"{"package":"xaero.pac.common.mixin","mixins":["MixinFabricBlock"]}"#,
            ),
        ];
        let ctor = block_member(
            BLOCK_CLASS,
            "<init>",
            &format!("({BLOCK_PROPERTIES_DESC})V"),
        );
        for order in [
            r#""snow.json","puzzles.json","claims.json""#,
            r#""claims.json","puzzles.json","snow.json""#,
        ] {
            let metadata =
                format!(r#"{{"schemaVersion":1,"id":"demo","version":"1.0","mixins":[{order}]}}"#);
            for changed in std::iter::once(None).chain((2..entries.len()).map(Some)) {
                let mut files = entries.clone();
                if let Some(i) = changed {
                    files[i].1[5] ^= 1;
                }
                let jar = jar_from_entries(
                    &files
                        .iter()
                        .map(|(k, v)| (k.as_str(), v.as_slice()))
                        .chain(configs.iter().map(|(k, v)| (*k, v.as_bytes())))
                        .chain([("fabric.mod.json", metadata.as_bytes())])
                        .collect::<Vec<_>>(),
                );
                let mut session = HostSession::new(
                    jar,
                    StdHost::with_counted_history(),
                    Arc::new(Routes::default()),
                );
                let mut ctx = session.enter();
                let hooks = ctx.block_hooks(&ctor, &[]).unwrap();
                assert!(
                    hooks.register && !hooks.graph,
                    "{order} {changed:?} {hooks:?}"
                );
                assert_eq!(ctx.host().unknown_host_call_count(), 1);
                assert_eq!(
                    hooks.conditional_property.as_deref(),
                    changed.is_none().then_some("layers"),
                    "{order} {changed:?}"
                );
            }
        }
    }

    #[test]
    fn verified_block_hooks_follow_selected_targets() {
        let block = "net/minecraft/world/level/block/";
        for (class, selector) in [
            ("Block", "registerDefaultState"),
            ("Block", "getStateDefinition"),
            ("Block", "createBlockStateDefinition"),
            ("Block", "defaultBlockState"),
            ("BaseEntityBlock", "<init>"),
            ("AbstractChestBlock", "<init>"),
            ("HorizontalDirectionalBlock", "<init>"),
            ("FenceBlock", "createBlockStateDefinition"),
            ("CrossCollisionBlock", "<init>"),
            ("TurtleEggBlock", "<init>"),
            ("state/BlockBehaviour", "<init>"),
            ("state/StateDefinition$Builder", "<init>"),
            ("state/StateDefinition$Builder", "add"),
            ("state/StateDefinition", "any"),
            ("state/StateDefinition", "createMultiPropertyStates"),
            ("state/StateDefinition", "getOwner"),
            ("state/StateHolder", "setValue"),
            ("state/StateHolder", "trySetValue"),
            ("state/StateHolder", "valueIndex"),
            ("state/StateHolder", "hasProperty"),
            ("state/BlockBehaviour$BlockStateBase", "getBlock"),
            ("state/BlockState", "<init>"),
            ("Block", "*"),
            ("Block", "playerDestroy"),
        ] {
            let target = format!("{block}{class}");
            let bytes = state_injection(&target, selector);
            let jar=jar_from_entries(&[
                ("demo/mixin/Extras.class",&bytes),
                ("demo.mixins.json",br#"{"package":"demo.mixin","mixins":["Extras"]}"#),
                ("fabric.mod.json",br#"{"schemaVersion":1,"id":"demo","version":"1.0","mixins":["demo.mixins.json"]}"#)
            ]);
            let mut session = HostSession::new(
                jar,
                StdHost::with_counted_history(),
                Arc::new(Routes::default()),
            );
            let mut ctx = session.enter();
            assert!(ctx.runtime.has_mixin_for_target(&target), "{target}");
            let mut bases = vec![
                BLOCK_CLASS.to_owned(),
                format!("{block}state/BlockBehaviour"),
            ];
            if !class.starts_with("state/") && class != "Block" {
                bases.insert(0, target.clone());
            }
            let ctor = block_member(&bases[0], "<init>", &format!("({BLOCK_PROPERTIES_DESC})V"));
            let hooks = ctx.block_hooks(&ctor, &bases[1..]).unwrap();
            assert_eq!(
                hooks.register,
                selector == "registerDefaultState",
                "{target} {selector}"
            );
            assert_eq!(
                hooks.graph,
                !matches!(selector, "registerDefaultState" | "playerDestroy"),
                "{target} {selector}"
            );
            assert_eq!(
                ctx.host().unknown_host_call_count(),
                usize::from(selector != "playerDestroy"),
                "{target} {selector}"
            );
            if selector == "registerDefaultState" {
                for base in ["FenceBlock", "TurtleEggBlock"] {
                    let sub = block_member(&format!("{block}{base}"), "<init>", &ctor.descriptor);
                    let before = ctx.host().unknown_host_call_count();
                    assert_eq!(ctx.block_hooks(&sub, &bases).unwrap(), hooks);
                    assert_eq!(ctx.host().unknown_host_call_count(), before + 2, "{base}");
                }
            }
        }
    }

    pub(super) fn jar_from_entries(entries: &[(&str, &[u8])]) -> NativeJar {
        use std::io::Write as _;
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        for (name, bytes) in entries {
            zip.start_file(*name, opts).unwrap();
            zip.write_all(bytes).unwrap();
        }
        let bytes = zip.finish().unwrap().into_inner();
        NativeJar::from_bytes(&bytes).unwrap()
    }

    #[test]
    fn component_and_vec3i_direct_models_match_general_instruction() {
        let component = "net/minecraft/network/chat/Component";
        let mutable = "net/minecraft/network/chat/MutableComponent";
        let block_pos = "net/minecraft/core/BlockPos";
        let mut routes = Routes::default();
        let literal = bind_leaf_and_general(
            &mut routes,
            Access::Static,
            component,
            "literal",
            "(Ljava/lang/String;)Lnet/minecraft/network/chat/MutableComponent;",
        );
        let comp_get_string = bind_leaf_and_general(
            &mut routes,
            Access::Interface,
            component,
            "getString",
            "()Ljava/lang/String;",
        );
        let mut_get_string = bind_leaf_and_general(
            &mut routes,
            Access::Virtual,
            mutable,
            "getString",
            "()Ljava/lang/String;",
        );
        let bp_init = bind(
            &mut routes,
            Access::Constructor,
            block_pos,
            "<init>",
            "(III)V",
        );
        let bp_x = bind_leaf_and_general(&mut routes, Access::Virtual, block_pos, "getX", "()I");
        let bp_y = bind_leaf_and_general(&mut routes, Access::Virtual, block_pos, "getY", "()I");
        let bp_z = bind_leaf_and_general(&mut routes, Access::Virtual, block_pos, "getZ", "()I");

        let mut host = StdHost::new();
        let jar = NativeJar::default();
        with_host_context(&jar, &mut host, &routes, |ctx| {
            // Component.literal("hi") and Component.literal(null) take direct path and match general.
            for text in [Value::Ref(Some("hi".into())), Value::Ref(None)] {
                let frame = ctx.runtime.next_frame_id;
                let direct = ctx.call(literal.0, None, std::slice::from_ref(&text))?;
                assert_eq!(ctx.runtime.next_frame_id, frame);
                let general = ctx.call(literal.1, None, std::slice::from_ref(&text))?;
                assert!(ctx.runtime.next_frame_id > frame);
                // Serial differs per allocation; rendered getString matches identically.
                assert_eq!(
                    ctx.call(comp_get_string.0, Some(&direct), &[])?,
                    ctx.call(comp_get_string.1, Some(&general), &[])?,
                );
            }
            // Literal getString takes direct path with 0 counts on both Component
            // and MutableComponent.
            let lit = host_component::literal("hello");
            for pair in [comp_get_string, mut_get_string] {
                let before_c = ctx.host().unknown_host_call_count();
                let frame = ctx.runtime.next_frame_id;
                let direct = ctx.call(pair.0, Some(&lit), &[])?;
                assert_eq!(ctx.runtime.next_frame_id, frame);
                assert_eq!(ctx.host().unknown_host_call_count() - before_c, 0);
                assert_eq!(direct, Value::Ref(Some("hello".into())));

                let before_g = ctx.host().unknown_host_call_count();
                let general = ctx.call(pair.1, Some(&lit), &[])?;
                assert!(ctx.runtime.next_frame_id > frame);
                assert_eq!(ctx.host().unknown_host_call_count() - before_g, 0);
                assert_eq!(direct, general);
            }
            // Concrete jar BlockPos(7, -2, 3) takes direct path and matches general.
            let made = ctx.call(
                bp_init,
                None,
                &[Value::Int(7), Value::Int(-2), Value::Int(3)],
            )?;
            for (pair, expected) in [(bp_x, 7), (bp_y, -2), (bp_z, 3)] {
                let frame = ctx.runtime.next_frame_id;
                let direct = ctx.call(pair.0, Some(&made), &[])?;
                assert_eq!(ctx.runtime.next_frame_id, frame);
                assert_eq!(direct, Value::Int(expected));
                let general = ctx.call(pair.1, Some(&made), &[])?;
                assert_eq!(direct, general);
            }
            // Host GameValue BlockPos handle takes direct path, records the call in StdHost's
            // call log identically to general, and returns identical coordinates.
            let host_pos = Value::Host(HostRef::new(HostKind::GameValue, "block-pos/4,-5,6"));
            for (pair, expected) in [(bp_x, 4), (bp_y, -5), (bp_z, 6)] {
                let calls_before = ctx.host().calls().len();
                let frame = ctx.runtime.next_frame_id;
                let direct = ctx.call(pair.0, Some(&host_pos), &[])?;
                assert_eq!(ctx.runtime.next_frame_id, frame);
                let direct_calls = ctx.host().calls()[calls_before..].to_vec();
                assert_eq!(direct, Value::Int(expected));

                let calls_before = ctx.host().calls().len();
                let general = ctx.call(pair.1, Some(&host_pos), &[])?;
                let general_calls = ctx.host().calls()[calls_before..].to_vec();
                assert_eq!(direct, general);
                assert_eq!(direct_calls.len(), 1);
                assert_eq!(
                    direct_calls, general_calls,
                    "host BlockPos Vec3iCoord call log must match general"
                );
            }
            // Non-component receiver declines to general and matches.
            let non_comp = Value::Ref(Some("plain".into()));
            let frame = ctx.runtime.next_frame_id;
            let direct = format!("{:?}", ctx.call(comp_get_string.0, Some(&non_comp), &[]));
            assert!(ctx.runtime.next_frame_id > frame);
            let general = format!("{:?}", ctx.call(comp_get_string.1, Some(&non_comp), &[]));
            assert_eq!(direct, general);

            // Uninitialized BlockPos (no x/y/z fields) declines to general.
            let uninit = ctx.allocate(block_pos)?;
            let frame = ctx.runtime.next_frame_id;
            let direct = format!("{:?}", ctx.call(bp_x.0, Some(&uninit), &[]));
            assert!(ctx.runtime.next_frame_id > frame);
            let general = format!("{:?}", ctx.call(bp_x.1, Some(&uninit), &[]));
            assert_eq!(direct, general);
            Ok(Value::Void)
        })
        .unwrap();

        // Translatable getString takes direct path and counts/taints identically
        // to general on both Component and MutableComponent (checked in clean
        // sessions so the first counted call's taint does not affect the second).
        let trans = host_component::translatable("chat.greeting");
        for pair in [comp_get_string, mut_get_string] {
            let observe = |route: RouteId, expect_direct: bool| {
                let mut h = StdHost::new();
                let mut out = None;
                with_host_context(&jar, &mut h, &routes, |ctx| {
                    let frame = ctx.runtime.next_frame_id;
                    let res = ctx.call(route, Some(&trans), &[]);
                    assert_eq!(ctx.runtime.next_frame_id == frame, expect_direct);
                    assert!(matches!(res, Err(NativeError::UnknownValueUsed { .. })));
                    out = Some((
                        format!("{res:?}"),
                        ctx.host().unknown_host_calls(),
                        ctx.runtime.has_any_uncertain_collection(),
                    ));
                    Ok(Value::Void)
                })
                .unwrap();
                out.unwrap()
            };
            let direct = observe(pair.0, true);
            let general = observe(pair.1, false);
            assert_eq!(direct, general);
            assert_eq!(direct.1.len(), 1);
        }
    }

    #[test]
    fn per_target_allow_list_fires_with_unrelated_mods_and_declines_every_exclusion() {
        let ident = "net/minecraft/resources/Identifier";
        let registry = "net/minecraft/core/DefaultedRegistry";
        let loader = "net/fabricmc/loader/api/FabricLoader";
        let component = "net/minecraft/network/chat/Component";
        let block_pos = "net/minecraft/core/BlockPos";
        let data_comp = "net/minecraft/core/component/DataComponentType";
        let mut routes = Routes::default();
        let get_path = bind_leaf_and_general(
            &mut routes,
            Access::Virtual,
            ident,
            "getPath",
            "()Ljava/lang/String;",
        );
        let from_parts = bind_leaf_and_general(
            &mut routes,
            Access::Static,
            ident,
            "fromNamespaceAndPath",
            "(Ljava/lang/String;Ljava/lang/String;)Lnet/minecraft/resources/Identifier;",
        );
        let contains_key = bind_leaf_and_general(
            &mut routes,
            Access::Interface,
            registry,
            "containsKey",
            "(Lnet/minecraft/resources/Identifier;)Z",
        );
        let get_instance = bind_leaf_and_general(
            &mut routes,
            Access::Static,
            loader,
            "getInstance",
            "()Lnet/fabricmc/loader/api/FabricLoader;",
        );
        let literal = bind_leaf_and_general(
            &mut routes,
            Access::Static,
            component,
            "literal",
            "(Ljava/lang/String;)Lnet/minecraft/network/chat/MutableComponent;",
        );
        let bp_init = bind(
            &mut routes,
            Access::Constructor,
            block_pos,
            "<init>",
            "(III)V",
        );
        let bp_x = bind_leaf_and_general(&mut routes, Access::Virtual, block_pos, "getX", "()I");
        let builder = bind_leaf_and_general(
            &mut routes,
            Access::Static,
            data_comp,
            "builder",
            "()Lnet/minecraft/core/component/DataComponentType$Builder;",
        );

        let stone = Value::Host(HostRef::new(HostKind::Identifier, "minecraft:stone"));
        let unrelated_cls = minimal_class_bytes("demo/Unrelated");
        let entity_mixin = mixin_class_bytes(
            "demo/mixin/EntityMixin",
            "net/minecraft/world/entity/Entity",
        );
        let mixin_cfg = br#"{"package":"demo.mixin","mixins":["EntityMixin"]}"#;
        let mod_json =
            br#"{"schemaVersion":1,"id":"demo","version":"1.0","mixins":["demo.mixins.json"]}"#;
        let multi_jar = jar_from_entries(&[
            ("demo/Unrelated.class", &unrelated_cls),
            ("demo/mixin/EntityMixin.class", &entity_mixin),
            ("demo.mixins.json", mixin_cfg),
            ("fabric.mod.json", mod_json),
        ]);
        let sibling_cls = minimal_class_bytes("other/Sibling");
        let sibling_jar = jar_from_entries(&[("other/Sibling.class", &sibling_cls)]);

        let mut host = StdHost::new();
        host.link_jar("sibling", &sibling_jar).unwrap();
        let items = host
            .get_static(&MethodRef {
                owner: "net/minecraft/core/registries/BuiltInRegistries".into(),
                name: "ITEM".into(),
                descriptor: "Lnet/minecraft/core/DefaultedRegistry;".into(),
            })
            .unwrap();

        // 1. With unrelated primary classes, linked classes, and an unrelated mixin, every
        //    DirectModel fires directly (0 frames) and matches general.
        with_host_context(&multi_jar, &mut host, &routes, |ctx| {
            assert!(!ctx.runtime.classes.is_empty());
            assert!(!ctx.runtime.linked.is_empty());
            assert!(
                ctx.runtime
                    .has_mixin_for_target("net/minecraft/world/entity/Entity")
            );
            let made_bp = ctx.call(
                bp_init,
                None,
                &[Value::Int(9), Value::Int(1), Value::Int(2)],
            )?;
            for (pair, recv, args) in [
                (get_path, Some(stone.clone()), vec![]),
                (contains_key, Some(items.clone()), vec![stone.clone()]),
                (get_instance, None, vec![]),
                (bp_x, Some(made_bp), vec![]),
            ] {
                let frame = ctx.runtime.next_frame_id;
                let direct = ctx.call(pair.0, recv.as_ref(), &args)?;
                assert_eq!(ctx.runtime.next_frame_id, frame, "expected direct path");
                let general = ctx.call(pair.1, recv.as_ref(), &args)?;
                assert_eq!(direct, general);
            }
            // Builder and literal also fire directly (0 frames).
            let f0 = ctx.runtime.next_frame_id;
            let _ = ctx.call(builder.0, None, &[])?;
            assert_eq!(ctx.runtime.next_frame_id, f0);
            let f1 = ctx.runtime.next_frame_id;
            let _ = ctx.call(literal.0, None, &[Value::Ref(Some("ok".into()))])?;
            assert_eq!(ctx.runtime.next_frame_id, f1);

            Ok(Value::Void)
        })
        .unwrap();

        let fresh_host = || {
            let mut h = StdHost::new();
            h.link_jar("sibling", &sibling_jar).unwrap();
            h
        };

        // Exclusion A: counted string operand forces general path (even with clean collections).
        with_host_context(&multi_jar, &mut fresh_host(), &routes, |ctx| {
            let tainted = ctx.runtime.new_object("java/lang/String");
            let tainted_key = jar_object::object_key(&tainted)
                .expect("allocated string has object key")
                .to_owned();
            ctx.runtime.counted_strings.insert(tainted_key);
            let f = ctx.runtime.next_frame_id;
            let direct = format!(
                "{:?}",
                ctx.call(
                    from_parts.0,
                    None,
                    &[tainted.clone(), Value::Ref(Some("x".into()))]
                )
            );
            assert!(
                ctx.runtime.next_frame_id > f,
                "counted string must decline direct path"
            );
            let general = format!(
                "{:?}",
                ctx.call(from_parts.1, None, &[tainted, Value::Ref(Some("x".into()))])
            );
            assert_eq!(direct, general);
            Ok(Value::Void)
        })
        .unwrap();

        // Exclusion B: failed_required_targets containing m.owner forces general path.
        with_host_context(&multi_jar, &mut fresh_host(), &routes, |ctx| {
            Arc::make_mut(&mut ctx.runtime.mixin_index.failed_required_targets).insert(
                ident.to_owned(),
                crate::runtime::interface_mixins::FailedTarget {
                    reason: "test".to_owned(),
                    certain: true,
                },
            );
            let f = ctx.runtime.next_frame_id;
            let direct = format!("{:?}", ctx.call(get_path.0, Some(&stone), &[]));
            assert!(
                ctx.runtime.next_frame_id > f,
                "failed target must decline direct path"
            );
            let general = format!("{:?}", ctx.call(get_path.1, Some(&stone), &[]));
            assert_eq!(direct, general);
            Ok(Value::Void)
        })
        .unwrap();

        // Exclusion C: host unknown values force RegistryContains (observes) to general path.
        with_host_context(&multi_jar, &mut fresh_host(), &routes, |ctx| {
            ctx.runtime.host.note_unknown_values();
            let f = ctx.runtime.next_frame_id;
            let direct = format!(
                "{:?}",
                ctx.call(contains_key.0, Some(&items), std::slice::from_ref(&stone))
            );
            assert!(
                ctx.runtime.next_frame_id > f,
                "unknown observation must decline direct path"
            );
            let general = format!(
                "{:?}",
                ctx.call(contains_key.1, Some(&items), std::slice::from_ref(&stone))
            );
            assert_eq!(direct, general);
            Ok(Value::Void)
        })
        .unwrap();

        // Exclusion D: uncertain collection forces host leaves to general path.
        with_host_context(&multi_jar, &mut fresh_host(), &routes, |ctx| {
            let map = ctx.allocate("java/util/IdentityHashMap")?;
            ctx.runtime.mark_collection_uncertain(&map);
            let f = ctx.runtime.next_frame_id;
            let direct = ctx.call(get_path.0, Some(&stone), &[])?;
            assert!(
                ctx.runtime.next_frame_id > f,
                "uncertain collection must decline direct path"
            );
            let general = ctx.call(get_path.1, Some(&stone), &[])?;
            assert_eq!(direct, general);
            Ok(Value::Void)
        })
        .unwrap();

        // Exclusion E: primary jar defining m.owner declines direct path.
        let ident_cls = minimal_class_bytes(ident);
        let owner_jar =
            jar_from_entries(&[("net/minecraft/resources/Identifier.class", &ident_cls)]);
        with_host_context(&owner_jar, &mut StdHost::new(), &routes, |ctx| {
            let f = ctx.runtime.next_frame_id;
            let direct = format!("{:?}", ctx.call(get_path.0, Some(&stone), &[]));
            assert!(
                ctx.runtime.next_frame_id > f,
                "primary jar owner must decline direct path"
            );
            let general = format!("{:?}", ctx.call(get_path.1, Some(&stone), &[]));
            assert_eq!(direct, general);
            Ok(Value::Void)
        })
        .unwrap();

        // Exclusion F: linked jar defining m.owner declines direct path.
        let with_linked_owner = jar_from_entries(&[("demo/Unrelated.class", &unrelated_cls)]);
        let mut linked_host = StdHost::new();
        linked_host.link_jar("owner", &owner_jar).unwrap();
        with_host_context(&with_linked_owner, &mut linked_host, &routes, |ctx| {
            let f = ctx.runtime.next_frame_id;
            let direct = format!("{:?}", ctx.call(get_path.0, Some(&stone), &[]));
            assert!(
                ctx.runtime.next_frame_id > f,
                "linked jar owner must decline direct path"
            );
            let general = format!("{:?}", ctx.call(get_path.1, Some(&stone), &[]));
            assert_eq!(direct, general);
            Ok(Value::Void)
        })
        .unwrap();

        // Exclusion G: active mixin targeting m.owner declines direct path.
        let ident_mixin = mixin_class_bytes("demo/mixin/IdentMixin", ident);
        let ident_cfg = br#"{"package":"demo.mixin","mixins":["IdentMixin"]}"#;
        let mixin_owner_jar = jar_from_entries(&[
            ("demo/mixin/IdentMixin.class", &ident_mixin),
            ("demo.mixins.json", ident_cfg),
            ("fabric.mod.json", mod_json),
        ]);
        with_host_context(&mixin_owner_jar, &mut StdHost::new(), &routes, |ctx| {
            assert!(ctx.runtime.has_mixin_for_target(ident));
            let f = ctx.runtime.next_frame_id;
            let direct = format!("{:?}", ctx.call(get_path.0, Some(&stone), &[]));
            assert!(
                ctx.runtime.next_frame_id > f,
                "mixin on owner must decline direct path"
            );
            let general = format!("{:?}", ctx.call(get_path.1, Some(&stone), &[]));
            assert_eq!(direct, general);
            Ok(Value::Void)
        })
        .unwrap();

        // Exclusion H (defence in depth): handle arguments whose runtime class is defined in a
        // jar or targeted by an active mixin must decline direct dispatch, not only receivers.
        with_host_context(&multi_jar, &mut fresh_host(), &routes, |ctx| {
            let route = &routes.entries[contains_key.0.index as usize];
            let clean_arg = Value::Host(HostRef::new(HostKind::JarObject, "clean/Other#1"));
            let jar_arg = Value::Host(HostRef::new(HostKind::JarObject, "demo/Unrelated#1"));
            let mixin_arg = Value::Host(HostRef::new(
                HostKind::JarObject,
                "net/minecraft/world/entity/Entity#1",
            ));
            assert!(
                ctx.runtime.can_direct_dispatch(
                    route,
                    DirectModel::RegistryContains,
                    Some(&items),
                    std::slice::from_ref(&clean_arg),
                ),
                "unrelated handle arg should remain eligible"
            );
            assert!(
                !ctx.runtime.can_direct_dispatch(
                    route,
                    DirectModel::RegistryContains,
                    Some(&items),
                    std::slice::from_ref(&jar_arg),
                ),
                "jar-defined handle arg must decline direct dispatch"
            );
            assert!(
                !ctx.runtime.can_direct_dispatch(
                    route,
                    DirectModel::RegistryContains,
                    Some(&items),
                    std::slice::from_ref(&mixin_arg),
                ),
                "mixin-targeted handle arg must decline direct dispatch"
            );
            Ok(Value::Void)
        })
        .unwrap();
    }

    /// Every `DirectModel` family must produce the exact same result, unknown-call count, and
    /// `StdHost` call log as general interpreter dispatch.
    #[test]
    fn every_direct_model_family_matches_general_call_log() {
        let mut routes = Routes::default();
        let data_builder = bind_leaf_and_general(
            &mut routes,
            Access::Static,
            "net/minecraft/core/component/DataComponentType",
            "builder",
            "()Lnet/minecraft/core/component/DataComponentType$Builder;",
        );
        let attach_builder = bind_leaf_and_general(
            &mut routes,
            Access::Static,
            "net/fabricmc/fabric/api/attachment/v1/AttachmentRegistry",
            "builder",
            "()Lnet/fabricmc/fabric/api/attachment/v1/AttachmentRegistry$Builder;",
        );
        let string_codec = bind_leaf_and_general(
            &mut routes,
            Access::Static,
            "net/minecraft/network/codec/ByteBufCodecs",
            "stringUtf8",
            "(I)Lnet/minecraft/network/codec/StreamCodec;",
        );
        let spec_cls = "net/neoforged/neoforge/common/ModConfigSpec";
        let spec_builder_cls = format!("{spec_cls}$Builder");
        let spec_builder_init = bind(
            &mut routes,
            Access::Constructor,
            &spec_builder_cls,
            "<init>",
            "()V",
        );
        let spec_build = bind(
            &mut routes,
            Access::Virtual,
            &spec_builder_cls,
            "build",
            &format!("()L{spec_cls};"),
        );
        let spec_loaded =
            bind_leaf_and_general(&mut routes, Access::Virtual, spec_cls, "isLoaded", "()Z");
        let shape_union = bind_leaf_and_general(
            &mut routes,
            Access::Static,
            voxel_shape::SHAPES,
            "or",
            voxel_shape::OR_ARRAY_DESC,
        );
        let ident_from = bind_leaf_and_general(
            &mut routes,
            Access::Static,
            "net/minecraft/resources/Identifier",
            "fromNamespaceAndPath",
            "(Ljava/lang/String;Ljava/lang/String;)Lnet/minecraft/resources/Identifier;",
        );
        let ident_path = bind_leaf_and_general(
            &mut routes,
            Access::Virtual,
            "net/minecraft/resources/Identifier",
            "getPath",
            "()Ljava/lang/String;",
        );
        let reg_contains = bind_leaf_and_general(
            &mut routes,
            Access::Interface,
            "net/minecraft/core/DefaultedRegistry",
            "containsKey",
            "(Lnet/minecraft/resources/Identifier;)Z",
        );
        let fl_inst = bind_leaf_and_general(
            &mut routes,
            Access::Static,
            "net/fabricmc/loader/api/FabricLoader",
            "getInstance",
            "()Lnet/fabricmc/loader/api/FabricLoader;",
        );
        let fl_game = bind_leaf_and_general(
            &mut routes,
            Access::Interface,
            "net/fabricmc/loader/api/FabricLoader",
            "getGameDir",
            "()Ljava/nio/file/Path;",
        );
        let comp_lit = bind_leaf_and_general(
            &mut routes,
            Access::Static,
            "net/minecraft/network/chat/Component",
            "literal",
            "(Ljava/lang/String;)Lnet/minecraft/network/chat/MutableComponent;",
        );
        let comp_str = bind_leaf_and_general(
            &mut routes,
            Access::Interface,
            "net/minecraft/network/chat/Component",
            "getString",
            "()Ljava/lang/String;",
        );
        let bp_init = bind(
            &mut routes,
            Access::Constructor,
            "net/minecraft/core/BlockPos",
            "<init>",
            "(III)V",
        );
        let bp_x = bind_leaf_and_general(
            &mut routes,
            Access::Virtual,
            "net/minecraft/core/BlockPos",
            "getX",
            "()I",
        );
        let vec_y = bind_leaf_and_general(
            &mut routes,
            Access::Virtual,
            "net/minecraft/core/Vec3i",
            "getY",
            "()I",
        );

        let jar = NativeJar::default();
        let mut host = StdHost::new();
        let items = host
            .get_static(&MethodRef {
                owner: "net/minecraft/core/registries/BuiltInRegistries".into(),
                name: "ITEM".into(),
                descriptor: "Lnet/minecraft/core/DefaultedRegistry;".into(),
            })
            .unwrap();
        let fl = host
            .invoke(
                &MethodRef {
                    owner: "net/fabricmc/loader/api/FabricLoader".into(),
                    name: "getInstance".into(),
                    descriptor: "()Lnet/fabricmc/loader/api/FabricLoader;".into(),
                },
                &[],
            )
            .unwrap();
        let stone = Value::Host(HostRef::new(HostKind::Identifier, "minecraft:stone"));
        let lit = host_component::literal("hello");
        let host_pos = Value::Host(HostRef::new(HostKind::GameValue, "block-pos/10,-20,30"));
        let shape_arr_desc = format!("[L{};", voxel_shape::VOXEL_SHAPE);

        with_host_context(&jar, &mut host, &routes, |ctx| {
            let b = ctx.call(spec_builder_init, None, &[])?;
            let spec = ctx.call(spec_build, Some(&b), &[])?;
            let shapes = ctx.array(&shape_arr_desc, vec![voxel_shape::block_shape()])?;
            let jar_pos = ctx.call(
                bp_init,
                None,
                &[Value::Int(1), Value::Int(2), Value::Int(3)],
            )?;

            let cases: [(&str, (RouteId, RouteId), Option<Value>, Vec<Value>, bool); 14] = [
                (
                    "ContentBuilder(DataComponent)",
                    data_builder,
                    None,
                    vec![],
                    false,
                ),
                (
                    "ContentBuilder(Attachment)",
                    attach_builder,
                    None,
                    vec![],
                    false,
                ),
                (
                    "StringCodec",
                    string_codec,
                    None,
                    vec![Value::Int(32)],
                    false,
                ),
                ("LoadedSpec", spec_loaded, Some(spec), vec![], true),
                (
                    "ShapeUnion",
                    shape_union,
                    None,
                    vec![voxel_shape::block_shape(), shapes],
                    true,
                ),
                (
                    "IdentifierText(fromParts)",
                    ident_from,
                    None,
                    vec![
                        Value::Ref(Some("minecraft".into())),
                        Value::Ref(Some("stone".into())),
                    ],
                    true,
                ),
                (
                    "IdentifierText(getPath)",
                    ident_path,
                    Some(stone.clone()),
                    vec![],
                    true,
                ),
                (
                    "RegistryContains",
                    reg_contains,
                    Some(items),
                    vec![stone],
                    true,
                ),
                ("FabricLoader(getInstance)", fl_inst, None, vec![], true),
                ("FabricLoader(getGameDir)", fl_game, Some(fl), vec![], true),
                (
                    "ComponentText(literal)",
                    comp_lit,
                    None,
                    vec![Value::Ref(Some("hi".into()))],
                    false,
                ),
                (
                    "ComponentText(getString)",
                    comp_str,
                    Some(lit),
                    vec![],
                    true,
                ),
                (
                    "Vec3iCoord(jar BlockPos)",
                    bp_x,
                    Some(jar_pos),
                    vec![],
                    true,
                ),
                (
                    "Vec3iCoord(host Vec3i)",
                    vec_y,
                    Some(host_pos),
                    vec![],
                    true,
                ),
            ];

            for (label, (leaf, general), recv, args, check_eq) in cases {
                let calls_0 = ctx.host().calls().len();
                let unk_0 = ctx.host().unknown_host_call_count();
                let frame_0 = ctx.runtime.next_frame_id;
                let direct_res = ctx.call(leaf, recv.as_ref(), &args)?;
                assert_eq!(
                    ctx.runtime.next_frame_id, frame_0,
                    "{label}: expected direct dispatch (0 frames)"
                );
                let direct_calls = ctx.host().calls()[calls_0..].to_vec();
                let direct_unk = ctx.host().unknown_host_call_count() - unk_0;

                let calls_1 = ctx.host().calls().len();
                let unk_1 = ctx.host().unknown_host_call_count();
                let frame_1 = ctx.runtime.next_frame_id;
                let general_res = ctx.call(general, recv.as_ref(), &args)?;
                assert!(
                    ctx.runtime.next_frame_id > frame_1,
                    "{label}: expected general dispatch (>= 1 frame)"
                );
                let general_calls = ctx.host().calls()[calls_1..].to_vec();
                let general_unk = ctx.host().unknown_host_call_count() - unk_1;

                if check_eq {
                    assert_eq!(direct_res, general_res, "{label}: result mismatch");
                }
                assert_eq!(direct_unk, general_unk, "{label}: unknown count mismatch");
                assert_eq!(
                    direct_calls, general_calls,
                    "{label}: StdHost call log differs between direct and general"
                );
            }
            Ok(Value::Void)
        })
        .unwrap();
    }

    #[test]
    fn in_place_collection_point_matches_full_rebuild_every_tick() {
        let mut routes = Routes::default();
        let spec = "net/neoforged/neoforge/common/ModConfigSpec";
        let builder = format!("{spec}$Builder");
        let new_b = routes
            .bind(
                Access::Constructor,
                MethodRef {
                    owner: builder.clone(),
                    name: "<init>".into(),
                    descriptor: "()V".into(),
                },
            )
            .unwrap();
        let comment = routes
            .bind(
                Access::Virtual,
                MethodRef {
                    owner: builder,
                    name: "comment".into(),
                    descriptor: format!("(Ljava/lang/String;)L{spec}$Builder;"),
                },
            )
            .unwrap();
        let routes = Arc::new(routes);

        let make_session = || {
            let mut host = StdHost::new();
            let (paths, files, bytes, mut dirs) = host.persistent_io_state();
            dirs.insert("/horizon/game/config".into());
            host.store_persistent_io_state(paths, files, bytes, dirs)
                .unwrap();
            HostSession::new(NativeJar::default(), host, routes.clone())
        };

        let mut fast = make_session();
        #[cfg(debug_assertions)]
        fast.set_collection_point_verify_every(1);
        let mut full = make_session();

        let file_init = MethodRef {
            owner: "java/io/File".into(),
            name: "<init>".into(),
            descriptor: "(Ljava/lang/String;)V".into(),
        };
        let out_cls = "java/io/FileOutputStream";
        let open_m = MethodRef {
            owner: out_cls.into(),
            name: "<init>".into(),
            descriptor: "(Ljava/lang/String;)V".into(),
        };
        let write_m = MethodRef {
            owner: out_cls.into(),
            name: "write".into(),
            descriptor: "(I)V".into(),
        };
        let close_m = MethodRef {
            owner: out_cls.into(),
            name: "close".into(),
            descriptor: "()V".into(),
        };

        let step = |s: &mut HostSession, tick: usize, held_stream: &mut Option<Value>| {
            match tick {
                // Quiet tick (nothing mutated).
                0 | 1 | 8 | 15 => {}
                // Allocate, retain, mutate fields.
                2 => {
                    let mut ctx = s.enter();
                    let b = ctx.call(new_b, None, &[]).unwrap();
                    let _ = ctx
                        .call(comment, Some(&b), &[Value::Ref(Some("hello".into()))])
                        .unwrap();
                    ctx.retain(&b);
                }
                // Mutate persistent statics and initialized classes.
                3 => {
                    let rt = s.runtime.as_deref_mut().unwrap();
                    Arc::make_mut(&mut rt.static_fields)
                        .insert("demo/A#X I".into(), Value::Int(42));
                    Arc::make_mut(&mut rt.initialized_classes).insert("demo/A".into());
                }
                // Create File objects + orphan `?text-reader:` entry to test sweep.
                4 => {
                    let mut ctx = s.enter();
                    let f = ctx.allocate("java/io/File").unwrap();
                    ctx.call_member(
                        Access::Constructor,
                        file_init.clone(),
                        Some(&f),
                        &[Value::Ref(Some("config/a.toml".into()))],
                    )
                    .unwrap();
                    ctx.retain(&f);
                    ctx.runtime
                        .io_paths
                        .insert("?text-reader:ghost#99".into(), "id".into());
                }
                // Open stream and keep it open across collection_point.
                5 => {
                    let mut ctx = s.enter();
                    let out = ctx.allocate(out_cls).unwrap();
                    ctx.retain(&out);
                    ctx.call_member(
                        Access::Constructor,
                        open_m.clone(),
                        Some(&out),
                        &[Value::Ref(Some("config/stream.bin".into()))],
                    )
                    .unwrap();
                    ctx.call_member(
                        Access::Virtual,
                        write_m.clone(),
                        Some(&out),
                        &[Value::Int(65)],
                    )
                    .unwrap();
                    *held_stream = Some(out);
                }
                // Write again & close held stream.
                6 => {
                    let out = held_stream.take().unwrap();
                    let mut ctx = s.enter();
                    ctx.call_member(
                        Access::Virtual,
                        write_m.clone(),
                        Some(&out),
                        &[Value::Int(66)],
                    )
                    .unwrap();
                    ctx.call_member(Access::Virtual, close_m.clone(), Some(&out), &[])
                        .unwrap();
                    ctx.forget_stream(&out);
                    ctx.release(&out);
                }
                // Nested `with_host_io` mutating files/dirs.
                7 => {
                    s.with_host_io(|host| {
                        let (paths, mut files, bytes, dirs) = host.persistent_io_state();
                        files.insert("/horizon/game/config/nested.txt".into(), "ok".into());
                        host.store_persistent_io_state(paths, files, bytes, dirs)
                    })
                    .unwrap()
                    .unwrap();
                }
                // Dirty ephemeral state (identity epoch, counted strings, string pool, counters).
                9 => {
                    let rt = s.runtime.as_deref_mut().unwrap();
                    rt.calls = 17;
                    rt.instructions = 999;
                    rt.next_frame_id = 5;
                    rt.counted_strings.insert("s#1".into());
                    rt.string_pool.note_literal("abc");
                    rt.bump_identity_epoch();
                    let _ = rt.host.replace_unknown_value_markers(false);
                }
                // Mutate host_mut(): linked_classes + withhold_folder.
                10 => {
                    Arc::make_mut(&mut s.host_mut().linked_classes).bump_cache_id();
                    s.host_mut().withhold_folder("/horizon/game/saves/w1");
                }
                // Install and then clear launch mixin decisions.
                11 => {
                    let d = crate::runtime::LaunchMixinDecisions::parse(&[
                        "?\tnet/minecraft/world/phys/shapes/Shapes".into(),
                    ])
                    .unwrap();
                    s.follow_launch_mixin_decisions(d);
                }
                12 => {
                    s.clear_launch_mixin_decisions();
                }
                // Trigger resident-heap GC (> 1,024 transient arrays).
                13 => {
                    let mut ctx = s.enter();
                    for _ in 0..1_100 {
                        let _ = ctx.array("[I", Vec::new()).unwrap();
                    }
                }
                // Quiet tick right after GC.
                14 => {}
                _ => {
                    let mut ctx = s.enter();
                    let _ = ctx.array("[B", vec![Value::Int(tick as i32)]).unwrap();
                }
            }
        };

        let mut held_fast = None;
        let mut held_full = None;
        for tick in 0..20 {
            step(&mut fast, tick, &mut held_fast);
            step(&mut full, tick, &mut held_full);

            let res_fast = fast.collection_point();
            let res_full = {
                let r = full.store();
                full.open();
                r
            };
            assert_eq!(
                res_fast.is_ok(),
                res_full.is_ok(),
                "tick {tick}: result mismatch: {res_fast:?} vs {res_full:?}"
            );
            #[cfg(debug_assertions)]
            {
                let mut snap_fast =
                    CollectionPointSnapshot::capture(fast.runtime.as_deref().unwrap());
                let mut snap_full =
                    CollectionPointSnapshot::capture(full.runtime.as_deref().unwrap());
                // Two distinct `NativeJar` instances have distinct `meta_cache` addresses, and
                // `LinkedClassTable::bump_cache_id()` allocates process-wide monotonic IDs;
                // exact pointer & cache_id identity within one session is already asserted on
                // every tick by `fast.set_collection_point_verify_every(1)`.
                snap_fast.mixin_cache_ptr = 0;
                snap_full.mixin_cache_ptr = 0;
                snap_fast.linked_cache_id = u64::from(snap_fast.linked_cache_id != 0);
                snap_full.linked_cache_id = u64::from(snap_full.linked_cache_id != 0);
                assert_eq!(snap_fast, snap_full, "tick {tick}: state diverged");
            }
        }
        assert!(fast.host().unwrap().collection_count() >= 1);
        assert_eq!(
            fast.host().unwrap().collection_count(),
            full.host().unwrap().collection_count()
        );
    }

    #[test]
    fn in_place_collection_point_capacity_errors_match_full_rebuild() {
        // 1. Resident heap overflow (> MAX_RESIDENT_ARRAYS retained arrays).
        let make = || {
            HostSession::new(
                NativeJar::default(),
                StdHost::new(),
                Arc::new(Routes::default()),
            )
        };
        let (mut fast, mut full) = (make(), make());
        for s in [&mut fast, &mut full] {
            let mut ctx = s.enter();
            for _ in 0..9_000 {
                let arr = ctx.array("[B", vec![Value::Int(1)]).unwrap();
                ctx.retain(&arr);
            }
        }
        let err_fast = fast.collection_point().unwrap_err().to_string();
        let err_full = {
            let r = full.store();
            full.open();
            r.unwrap_err().to_string()
        };
        assert_eq!(err_fast, err_full);
        assert_eq!(
            fast.host().unwrap().collection_count(),
            full.host().unwrap().collection_count()
        );

        // 2. Virtual I/O overflow (> MAX_PERSISTENT_IO_ENTRIES files) rolls back runtime tables.
        let (mut fast, mut full) = (make(), make());
        for s in [&mut fast, &mut full] {
            let rt = s.runtime.as_deref_mut().unwrap();
            for i in 0..4_097 {
                rt.io_files
                    .insert(format!("/horizon/game/f{i}"), String::new());
            }
        }
        let err_fast = fast.collection_point().unwrap_err().to_string();
        let err_full = {
            let r = full.store();
            full.open();
            r.unwrap_err().to_string()
        };
        assert_eq!(err_fast, err_full);
        assert!(fast.runtime.as_deref().unwrap().io_files.is_empty());
        assert_eq!(
            *fast.runtime.as_deref().unwrap().io_files,
            *full.runtime.as_deref().unwrap().io_files
        );

        // 3. Persistent static overflow counts `<persistent-statics>` and rolls back runtime.
        let (mut fast, mut full) = (make(), make());
        for s in [&mut fast, &mut full] {
            let rt = s.runtime.as_deref_mut().unwrap();
            let fields = Arc::make_mut(&mut rt.static_fields);
            for i in 0..=crate::runtime::MAX_PERSISTENT_CLASS_FIELDS {
                fields.insert(format!("demo/C#F{i} I"), Value::Int(i as i32));
            }
        }
        fast.collection_point().unwrap();
        {
            let r = full.store();
            full.open();
            r.unwrap();
        }
        assert!(fast.runtime.as_deref().unwrap().static_fields.is_empty());
        assert_eq!(
            fast.host().unwrap().unknown_host_calls(),
            full.host().unwrap().unknown_host_calls()
        );
    }

    #[test]
    fn in_place_collection_point_preserves_quiet_cow_table_sharing() {
        let mut session = HostSession::new(
            NativeJar::default(),
            StdHost::new(),
            Arc::new(Routes::default()),
        );
        #[cfg(debug_assertions)]
        session.set_collection_point_verify_every(0);
        {
            let mut ctx = session.enter();
            let f = ctx.allocate("java/io/File").unwrap();
            ctx.call_member(
                Access::Constructor,
                MethodRef {
                    owner: "java/io/File".into(),
                    name: "<init>".into(),
                    descriptor: "(Ljava/lang/String;)V".into(),
                },
                Some(&f),
                &[Value::Ref(Some("config/stay.toml".into()))],
            )
            .unwrap();
            ctx.retain(&f);
        }
        session.collection_point().unwrap();
        let (paths_before, statics_before, cache_before) = {
            let rt = session.runtime.as_deref().unwrap();
            (
                std::ptr::from_ref(&*rt.io_paths) as usize,
                Arc::as_ptr(&rt.static_fields) as usize,
                Arc::as_ptr(&rt.mixin_index.cache) as usize,
            )
        };
        for _ in 0..10 {
            session.collection_point().unwrap();
        }
        let rt = session.runtime.as_deref().unwrap();
        assert_eq!(
            std::ptr::from_ref(&*rt.io_paths) as usize,
            paths_before,
            "quiet ticks must share io_paths without cloning"
        );
        assert!(rt.io_paths.same_table(&rt.host.io_paths));
        assert_eq!(
            Arc::as_ptr(&rt.static_fields) as usize,
            statics_before,
            "quiet ticks must share static_fields without cloning"
        );
        assert_eq!(
            Arc::as_ptr(&rt.mixin_index.cache) as usize,
            cache_before,
            "quiet ticks must keep RuntimeMixinState::cache"
        );
    }
}

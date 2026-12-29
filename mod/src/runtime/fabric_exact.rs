//! Fabric Loader 0.20.1's `ModContainer` metadata and origin, answered exactly for the HotSpot
//! launcher (`docs/hotspot/fabric.md`, "ModContainer metadata").
//!
//! HotSpot hands a mod a live object, and the mod can see its class (`getClass()`), its
//! `toString`, its identity and every member. A handle that crosses must therefore be an object
//! of the class real Fabric Loader 0.20.1 returns, with that class's real name and hierarchy (the
//! shim surface holds every loader class under its own name). The interpreter's handles in
//! `host_fabric_loader.rs` carry no exact class and answer from Fabric Loader 0.19.5's metadata
//! for the loader's built-in mods, so on HotSpot they would be wrong where they are not counted.
//! This module is the HotSpot side's allow-list instead. It is off unless the launcher calls
//! [`StdHost::set_exact_fabric_mods`], which the interpreter never does.
//!
//! **What the launcher hands over.** For each mod jar in the run whose container Decaf can place
//! exactly (`decaf-hotspot`'s `loader/fabric.rs`): the jar's own `fabric.mod.json` (read from its
//! bytes by `fabric_json`, the one reader) and its origin. Real Fabric parses that same document with `V1ModMetadataParser`,
//! and the run holds the same jar:
//!
//! * a jar given on the command line is what Fabric finds in its mods folder: a `PATH` origin
//!   over the jar's real path (`ModDiscoverer` takes `LoaderUtil.normalizeExistingPath`, which is
//!   `Path.toRealPath()`), whose `toString` is that path;
//! * a Jar-in-Jar archive is a `NESTED` origin over its one parent's mod id and its zip entry
//!   name (`ModContainerImpl.<init>`: `new ModOriginImpl(parentModId, candidate.getLocalPath())`,
//!   the local path being `ZipEntry.getName()`). The launcher takes both from the real loader's
//!   selection: the parents that survived it (`ModResolver.resolve` takes every candidate it
//!   left out of `getParentMods()`) and `getLocalPath()`. An archive with two surviving parents
//!   names the first in discovery order. The sorted parent report loses this order, so the
//!   launcher leaves the origin out.
//!
//! The loader's own `fabricloader` mod is handed over too ([`FabricExactMod::fabric_loader`]):
//! its metadata is the 0.20.1 jar's own document, verbatim, so it is exact, and its origin (the
//! real loader jar's path) is counted.
//!
//! A mod not handed over (the loader's built-ins `java`, `minecraft`,
//! `mixinextras`, the Fabric API ids the host provides, an ambiguous Jar-in-Jar copy) keeps its
//! container, and Decaf has no exact copy of the object 0.20.1 builds for it. Two things about
//! that object are certain all the same, its class and its id, and a mod that loops
//! `getAllMods()` calling `getMetadata().getId()` (Servux's `StringUtils.getModVersion`) needs
//! no more. So `getMetadata` answers an *id-only* handle: a `BuiltinMetadataWrapper` for `java`
//! and `minecraft` (`ModCandidateImpl.createBuiltin`), a `V1ModMetadata` for any other container
//! whose document is schema 1. Only `getId` is answered on it; every other member is counted, and
//! so is `getOrigin`. A container with no schema-1 document is counted at `getMetadata`.
//!
//! **Answered**, each checked against the real loader by `crates/decaf-hotspot/tests/modmeta/`
//! (`Oracle.java`, run under `unshare -rn`):
//!
//! | Receiver | Member | Answer |
//! |---|---|---|
//! | `ModContainerImpl` | `getMetadata` (both descriptors), `getInfo` | the `V1ModMetadata` handle |
//! | `ModContainerImpl` | `getOrigin` | the `ModOriginImpl` handle |
//! | `ModContainerImpl` | `getContainingMod` | the container of the resolver's `parentModId`, or empty |
//! | `V1ModMetadata` | `getId`, `getType` (`fabric`), `getSchemaVersion` (`1`) | |
//! | `V1ModMetadata` | `getName` | `name`, or the id when absent or empty |
//! | `V1ModMetadata` | `getDescription` | `description`, or `""` when absent |
//! | `V1ModMetadata` | `getEnvironment` | `*` or absent `UNIVERSAL`, `client`, `server` |
//! | `V1ModMetadata` | `containsCustomValue`, `containsCustomElement` | `custom` has the key |
//! | `V1ModMetadata` | `getCustomValue` of a key `custom` lacks (`null` included) | `null` |
//! | `V1ModMetadata` | `getCustomValues` | the map handle below, one per metadata |
//! | `V1ModMetadata` | `getProvides` | the `provides` strings' handle, one per metadata (realpack-r6) |
//! | `BuiltinMetadataWrapper` | `containsCustomValue`, `getCustomValue`, `getCustomValues`, `getProvides` | `false`, `null`, the shared empty map, the shared empty list |
//! | the `getCustomValues` map | `get`, `containsKey` of a `String` key it lacks, or `null`; `size`, `isEmpty` | |
//! | `V1ModMetadata` | `getVersion` | the version handle, only where its class is exact |
//! | `BuiltinMetadataWrapper`, id-only `V1ModMetadata` | `getId` | the container's id |
//! | `ModOriginImpl` | `getKind`, `toString` | |
//! | `ModOriginImpl` | `getParentModId`, `getParentSubLocation` | on a `NESTED` origin |
//!
//! `getClass()`, `equals`, `hashCode` and `Object.toString` on the metadata are the JVM's own on
//! the shim object: `V1ModMetadata` and `ModOriginImpl` override none of them but
//! `ModOriginImpl.toString`, which is above.
//!
//! **Custom values** (realpack-r5). `V1ModMetadataParser` reads `custom` into a `HashMap`, and
//! `V1ModMetadata`'s constructor keeps `Collections.unmodifiableMap(customValues)` in a final
//! field, which `getCustomValues()` returns (bytecode, 0.20.1); `AbstractModMetadata`'s
//! `getCustomValue(key)` is `getCustomValues().get(key)` and `containsCustomValue(key)` its
//! `containsKey(key)`. A `BuiltinMetadataWrapper` forwards all three to its `BuiltinModMetadata`,
//! whose answers are constants: `false`, `null` and `Collections.emptyMap()` (one shared object,
//! `Collections.EMPTY_MAP`). So a key the document's `custom` lacks is answered (`null`), and the
//! map is answered as an object of its own, kept per metadata: `get` and `containsKey` of a
//! `String` (or `null`) key it lacks, `size` and `isEmpty`. A present value is a
//! `CustomValueImpl$…` this module does not build, so `getCustomValue` and `get` of a key the
//! document has are counted, and so is every other member of the map: iteration (a `HashMap`'s
//! order), `toString`, `hashCode`, `equals` of another object, and a key of another class (whose
//! own `equals` `HashMap.get` would call). The map crosses as a carrier of `Map`, so its
//! `getClass()` is the carrier's, not `Collections$UnmodifiableMap`: the residual every host
//! collection has (`docs/hotspot/bridge.md`, F3).
//!
//! **Counted**: every other member (authors, contributors, contact, license, provides,
//! dependencies, present custom values, icon paths, `getPaths`), each of which hands out an object of a
//! loader class this module does not model (`SimplePerson`, `ContactInformationImpl`,
//! `CustomValueImpl$…`, `ModDependencyImpl`, the loader's own lists), and the members that throw
//! on the origin's kind (`getPaths` on `NESTED`, the parent accessors on `PATH`). A metadata
//! document whose `schemaVersion` is not `1` (Fabric's `V0ModMetadata`) is never handed out, nor
//! an `environment` other than a string, nor an argument of `null`.

use super::*;
use crate::runtime::host_fabric_loader as loader;
use crate::runtime::host_ref::{HostKind, HostRef, Methods, Nested};

pub(crate) const CONTAINER_IMPL: &str = "net/fabricmc/loader/impl/ModContainerImpl";
pub(crate) const V1_MOD_METADATA: &str = "net/fabricmc/loader/impl/metadata/V1ModMetadata";
pub(crate) const MOD_ORIGIN_IMPL: &str = "net/fabricmc/loader/impl/metadata/ModOriginImpl";
/// The class of a game-provider built-in's metadata (`java`, `minecraft`):
/// `ModCandidateImpl.createBuiltin` wraps its `BuiltinModMetadata` in one.
pub(crate) const BUILTIN_METADATA_WRAPPER: &str =
    "net/fabricmc/loader/impl/discovery/BuiltinMetadataWrapper";
pub(crate) const CUSTOM_VALUE_IMPL: &str = "net/fabricmc/loader/impl/metadata/CustomValueImpl";
pub(crate) const CUSTOM_VALUE_OBJECT: &str =
    "net/fabricmc/loader/impl/metadata/CustomValueImpl$ObjectImpl";
pub(crate) const CUSTOM_VALUE_ARRAY: &str =
    "net/fabricmc/loader/impl/metadata/CustomValueImpl$ArrayImpl";
pub(crate) const CUSTOM_VALUE_STRING: &str =
    "net/fabricmc/loader/impl/metadata/CustomValueImpl$StringImpl";
pub(crate) const CUSTOM_VALUE_NUMBER: &str =
    "net/fabricmc/loader/impl/metadata/CustomValueImpl$NumberImpl";
pub(crate) const CUSTOM_VALUE_BOOLEAN: &str =
    "net/fabricmc/loader/impl/metadata/CustomValueImpl$BooleanImpl";
pub(crate) const CUSTOM_VALUE_NULL: &str =
    "net/fabricmc/loader/impl/metadata/CustomValueImpl$NullImpl";
/// The ids Fabric Loader 0.20.1 builds with `createBuiltin`: `ModDiscoverer` adds `java`, and
/// `MinecraftGameProvider.getBuiltinMods` adds `minecraft`.
const BUILTIN_WRAPPED_IDS: &[&str] = &["java", "minecraft"];

/// The owners a call on a container can name: the API interface, the deprecated class the
/// implementation extends, and the implementation (a HotSpot shim stub names its own class).
const CONTAINER_OWNERS: &[&str] = &[
    "net/fabricmc/loader/api/ModContainer",
    "net/fabricmc/loader/ModContainer",
    CONTAINER_IMPL,
];
/// `V1ModMetadata`'s hierarchy: the owners a call on its object can name.
const METADATA_OWNERS: &[&str] = &[
    "net/fabricmc/loader/api/metadata/ModMetadata",
    "net/fabricmc/loader/metadata/LoaderModMetadata",
    "net/fabricmc/loader/impl/metadata/LoaderModMetadata",
    "net/fabricmc/loader/impl/metadata/AbstractModMetadata",
    V1_MOD_METADATA,
    BUILTIN_METADATA_WRAPPER,
];
const ORIGIN_OWNERS: &[&str] = &[
    "net/fabricmc/loader/api/metadata/ModOrigin",
    MOD_ORIGIN_IMPL,
];
const LOADER_OWNERS: &[&str] = &[
    "net/fabricmc/loader/api/FabricLoader",
    "net/fabricmc/loader/FabricLoader",
    "net/fabricmc/loader/impl/FabricLoaderImpl",
];
const CUSTOM_VALUE_OWNERS: &[&str] = &[
    "net/fabricmc/loader/api/metadata/CustomValue",
    "net/fabricmc/loader/api/metadata/CustomValue$CvObject",
    "net/fabricmc/loader/api/metadata/CustomValue$CvArray",
    CUSTOM_VALUE_IMPL,
    CUSTOM_VALUE_OBJECT,
    CUSTOM_VALUE_ARRAY,
    CUSTOM_VALUE_STRING,
    CUSTOM_VALUE_NUMBER,
    CUSTOM_VALUE_BOOLEAN,
    CUSTOM_VALUE_NULL,
];
/// Container members that hand out a path. Fabric's answer is the jar's own file system (or the
/// extracted copy of a nested jar). Since realpack-r7, HotSpot answers the first four for an
/// exact mod whose jar it holds ([`FabricExactMod::jar`], [`FabricExactRoot`]); every other case
/// is counted in exact mode, where the interpreter answers its virtual `/horizon/game/mods/<id>` root.
/// `getCodeSourcePaths` is always counted: it is the jar's host path.
const CONTAINER_PATH_MEMBERS: &[&str] = &[
    "getRootPaths",
    "getRootPath",
    "getPath",
    "findPath",
    "getCodeSourcePaths",
];

/// Where Fabric Loader 0.20.1 says a container came from (`ModOriginImpl`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FabricExactOrigin {
    /// `Kind.PATH` over one path: the jar's real path, as `toRealPath()` gives it.
    Path(String),
    /// `Kind.NESTED`: the one parent's mod id and the zip entry name in that parent. The entry
    /// is `None` where Fabric's own answer is not the same in every run (a discovery thread race
    /// over identical nested bytes, `loader::real::Nested::entry_certain` in decaf-hotspot):
    /// `getParentSubLocation` and `toString` are counted then, `getParentModId` still answered.
    Nested {
        parent: String,
        entry: Option<String>,
    },
}

/// One mod the launcher can place exactly: its own `fabric.mod.json` and its origin, `None`
/// where Decaf has no exact copy of it (`getOrigin` is counted then).
#[derive(Clone, Debug)]
pub struct FabricExactMod {
    pub document: serde_json::Value,
    pub origin: Option<FabricExactOrigin>,
    /// realpack-r7/r8: the jar Fabric Loader 0.20.1 opens as this mod's root
    /// (`ModContainerImpl.obtainRootPath`: a read-only zip file system over its one code source
    /// path), or `None` where Decaf has no such file (the loader's own mods, the built-ins).
    /// HotSpot's bridge opens a JDK zip file system over it for `getRootPaths` and the lookups
    /// built on it ([`FabricExactRoot`]).
    pub jar: Option<FabricExactJar>,
}

/// One mod's container and what `getMetadata()`, then `getVersion()`, then
/// `getFriendlyString()` answer on it ([`StdHost::exact_mod_rows`]).
#[derive(Clone, Debug, PartialEq)]
pub struct FabricModRow {
    pub container: Value,
    pub metadata: Option<Value>,
    pub version: Option<(Value, String)>,
}

/// realpack-r8: a mod jar as Decaf holds it and as the game would show it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FabricExactJar {
    /// The host file with the jar's bytes: a root jar's real path, or Decaf's private copy of
    /// Fabric's own extracted copy of a nested jar. Only Decaf's sandbox reads it; no mod sees it.
    pub file: String,
    /// The path 0.20.1 would open in the install Decaf presents (`getGameDir()` is
    /// `/horizon/game`, `getModsDir()` `/horizon/game/mods`): `/horizon/game/mods/<file name>` for a root
    /// jar, `/horizon/game/.fabric/processedMods/<Fabric's file name>` for a nested one. The zip
    /// file system's `toString()`, every `toUri()` under it and a root's origin print this.
    pub shown: String,
    /// wave-1220 P2: how much of the jar Decaf can show ([`FabricJarKind`]). Every mod jar is
    /// [`FabricJarKind::Placed`]; the others are the loader's built-in containers.
    pub kind: FabricJarKind,
}

/// wave-1220 P2: what a container root's answers may show. Real Fabric Loader 0.20.1 gives every
/// container, the built-ins included, a `Collections.singletonList` of roots
/// (`ModContainerImpl.obtainRootPath`: a read-only zip file system over each code source jar, the
/// path itself for a folder). A probe mod on the real 26.3 server pinned the built-ins' roots
/// (`docs/hotspot/fabric.md`, "Mod roots"). The bridge opens each in
/// `decaf/rt/sandbox/JarRoots.java`, which counts what a kind cannot show.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FabricJarKind {
    /// A jar whose bytes and place in the presented install are both certain: every jar mod,
    /// and the loader's nested `mixinextras`, which `copyToDir` extracts under a name its bytes
    /// fix. Every answer is the JDK's own over the jar.
    #[default]
    Placed,
    /// `fabricloader`: the pinned loader jar's own bytes, whose place in the install is the
    /// launcher's layout (the installer's `fabric-server-launch.jar` reads it from
    /// `libraries/...`, other launchers keep it elsewhere). Names and bytes are exact; whatever
    /// prints the archive's path (`Path#toUri`, `Path#getFileSystem`) is counted.
    Unplaced,
    /// `minecraft` on a server launch: the game jar's entry names only (a committed index of the
    /// 26.3 server jar, in central directory order). On a client launch, the names of the pinned
    /// client jar the launcher was given, if any. As [`Self::Unplaced`], and every member that
    /// reads an entry's bytes or size is counted, except `Files.readString` and
    /// `Files.newInputStream` of the client jar's structure sets, whose bytes the launcher copies
    /// from that jar.
    NamesOnly,
    /// `java`: its one root is the `java.home` folder (`ModDiscoverer.createJavaMod`), a
    /// default-file-system path. Only `findPath` of a plain relative name is answered:
    /// `Optional.empty()` where the JDK install has no such file (refused where it has).
    JavaHome,
}

impl FabricJarKind {
    /// The kind's name, as a root handle and `JarRoots` carry it.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Placed => "placed",
            Self::Unplaced => "unplaced",
            Self::NamesOnly => "names-only",
            Self::JavaHome => "java-home",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        [
            Self::Placed,
            Self::Unplaced,
            Self::NamesOnly,
            Self::JavaHome,
        ]
        .into_iter()
        .find(|kind| kind.as_str() == text)
    }
}

/// Fabric Loader 0.20.1's own `fabric.mod.json` (Apache-2.0), verbatim from
/// `fabric-loader-0.20.1.jar`: the document its `fabricloader` container's `V1ModMetadata` is
/// parsed from. `crates/decaf-hotspot/tests/fabric_modmeta.rs` reads the same file out of the
/// real jar and checks every answer against the real loader's.
const FABRIC_LOADER_0_20_1: &str = r#"{
  "schemaVersion": 1,
  "id": "fabricloader",
  "name": "Fabric Loader",
  "version": "0.20.1",
  "environment": "*",
  "description": "The base mod loader.",
  "contact": {
    "homepage": "https://fabricmc.net",
    "irc": "ircs://irc.esper.net:6697/fabric",
    "issues": "https://github.com/FabricMC/fabric-loader/issues",
    "sources": "https://github.com/FabricMC/fabric-loader"
  },
  "license": "Apache-2.0",
  "icon": "assets/fabricloader/icon.png",
  "authors": [
    "FabricMC"
  ],
  "jars": [
    {
      "file": "META-INF/jars/mixinextras-fabric-0.5.5.jar"
    }
  ]
}
"#;

/// MixinExtras 0.5.5's `fabric.mod.json` (MIT), verbatim from the
/// `META-INF/jars/mixinextras-fabric-0.5.5.jar` that `fabric-loader-0.20.1.jar` nests: the
/// document its `mixinextras` container's `V1ModMetadata` is parsed from.
/// `crates/decaf-hotspot/tests/fabric_modmeta.rs` reads the same file out of the real jar and
/// checks every answer against the real loader's.
const MIXINEXTRAS_0_5_5: &str = r#"{
  "schemaVersion": 1,
  "id": "mixinextras",
  "provides": [
    "com_github_llamalad7_mixinextras"
  ],
  "version": "0.5.5",
  "name": "MixinExtras",
  "description": "Companion library to Mixin with lots of features to improve the compatibility and concision of your mixins!",
  "authors": [
    "LlamaLad7"
  ],
  "contact": {
    "homepage": "https://github.com/LlamaLad7/MixinExtras",
    "sources": "https://github.com/LlamaLad7/MixinExtras"
  },
  "license": "MIT",
  "environment": "*",
  "mixins": [
    "mixinextras.init.mixins.json"
  ],
  "depends": {
    "fabricloader": ">=0.14.25"
  },
  "custom": {
    "modmenu": {
      "badges": [ "library" ]
    }
  }
}
"#;

impl FabricExactMod {
    /// The mod read from its jar's `fabric.mod.json` bytes, or `None`. Those bytes are read by
    /// Decaf's one `fabric.mod.json` reader ([`crate::runtime::fabric_json::fabric_mod_json`]), the
    /// document Fabric Loader 0.20.1's own reader builds. It refuses what that reader would
    /// read differently: a V0 or later schema, a key repeated outside the root's `custom` (the
    /// V1 parser reads a second `custom` into the first, a second `name` over it), a leniency
    /// it does not model. A refused document stays counted. Two more are not exact:
    /// - another `id` than the container's;
    /// - a `version` that is missing, not a string, or empty: `VersionParser.parse` throws on
    ///   it ("Version must be a non-empty string!") and Fabric does not load the mod.
    ///
    /// `origin` is `None` where the document is certain but the origin is not (realpack-r5: a
    /// Jar-in-Jar copy with two surviving parents): the metadata is exact, `getOrigin` counted.
    pub fn from_bytes(
        id: &str,
        bytes: &[u8],
        origin: impl Into<Option<FabricExactOrigin>>,
    ) -> Option<Self> {
        let document = crate::runtime::fabric_json::fabric_mod_json(bytes).ok()?;
        let fields = document.as_object()?;
        (fields.get("id")?.as_str()? == id
            && fields
                .get("version")?
                .as_str()
                .is_some_and(|v| !v.is_empty()))
        .then(|| Self {
            document,
            origin: origin.into(),
            jar: None,
        })
    }

    /// This mod with `jar` as the jar its root is opened over ([`Self::jar`]).
    pub fn with_jar(self, jar: impl Into<Option<FabricExactJar>>) -> Self {
        Self {
            jar: jar.into(),
            ..self
        }
    }

    /// The loader's own `fabricloader` mod: its metadata is exact, from the 0.20.1 jar's own
    /// document. Its origin is a `PATH` over the real loader jar, which a Decaf run does not
    /// have, so `getOrigin` stays counted.
    pub fn fabric_loader() -> Self {
        Self {
            document: crate::runtime::fabric_json::fabric_mod_json_text(FABRIC_LOADER_0_20_1)
                .expect("Fabric Loader 0.20.1's fabric.mod.json parses"),
            origin: None,
            jar: None,
        }
    }

    /// The loader's nested `mixinextras` mod (realpack-r5): its metadata is exact, from the
    /// document of the MixinExtras 0.5.5 jar Fabric Loader 0.20.1 nests. A launch in which
    /// Fabric would select another MixinExtras is refused before the JVM starts
    /// (`docs/hotspot/mixin.md`, the builtin MixinExtras row), so in every launch that runs,
    /// Fabric's `mixinextras` container holds this document. Its origin (a `NESTED` origin under
    /// the loader, whose discovery Decaf does not replay) stays counted.
    pub fn mixinextras() -> Self {
        Self {
            document: crate::runtime::fabric_json::fabric_mod_json_text(MIXINEXTRAS_0_5_5)
                .expect("MixinExtras 0.5.5's fabric.mod.json parses"),
            origin: None,
            jar: None,
        }
    }
}

impl NativeJar {
    /// This jar as an exact mod at `origin` ([`FabricExactMod::from_bytes`] over its own
    /// `fabric.mod.json`), or `None`.
    ///
    /// On a HotSpot launch every jar handed here was already read through
    /// [`crate::runtime::fabric_json::fabric_mod_json`] at load, and a document that reader refuses (a
    /// duplicated root key, the B4 case) refuses the launch there. So `from_bytes`'s refusal
    /// of such a document is not reached from a launch; it stays because this is a public entry
    /// that cannot assume its caller loaded the jar that way, and its unit test pins it.
    pub fn fabric_exact_mod(
        &self,
        origin: impl Into<Option<FabricExactOrigin>>,
    ) -> Option<FabricExactMod> {
        let id = self.fabric_id.as_deref()?;
        let bytes = self.resource_bytes.get("fabric.mod.json")?;
        FabricExactMod::from_bytes(id, &bytes.transient(), origin)
    }
}

/// The metadata handle's class: its key is `[id]` for a `V1ModMetadata` and `[id, "builtin"]`
/// for a `BuiltinMetadataWrapper` ([`metadata`]). The key is read back as its markers, so an id
/// that itself ends in `builtin` cannot change the class.
pub(crate) fn metadata_class(key: &str) -> &'static str {
    let builtin = crate::runtime::split_capture_markers(key).is_ok_and(|markers| {
        markers.len() == 2
            && crate::runtime::parse_value_marker(&markers[1]).is_ok_and(|tag| tag == text(BUILTIN_TAG))
    });
    if builtin {
        BUILTIN_METADATA_WRAPPER
    } else {
        V1_MOD_METADATA
    }
}

/// The `Version` class Fabric Loader 0.20.1's `VersionParser.parse(text, false)` builds for
/// `text`, for the texts whose `toString` is `text` itself, or `None` where Decaf cannot be
/// sure (that text's `toString` is then counted). No parser: two conservative shapes, both
/// checked against the real loader on every run (`crates/decaf-hotspot/tests/fabric_modmeta.rs`):
/// - `SemanticVersionImpl`, whose `toString` is `buildFriendlyName()` (components joined by
///   `.`, then `-prerelease`, then `+build`): one or more components of 1 to 9 digits without
///   a leading zero (so `parseInt` gives the text back; `"2026.01.05"` prints `2026.1.5` and is
///   left out), then optional `-` and `+` parts of dot-separated `[0-9A-Za-z-]` identifiers;
/// - `StringVersion`, whose `toString` is the text: wave-1220 P2, every text the constructor
///   surely refuses (`fabric_version::string_version_certain`; it was letters only before).
pub fn fabric_version_display_class(text: &str) -> Option<&'static str> {
    fn identifiers(part: &str) -> bool {
        part.split('.')
            .all(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
    }
    let (rest, build) = match text.split_once('+') {
        Some((rest, build)) => (rest, Some(build)),
        None => (text, None),
    };
    let (core, prerelease) = match rest.split_once('-') {
        Some((core, prerelease)) => (core, Some(prerelease)),
        None => (rest, None),
    };
    let components = core.split('.').all(|c| {
        (1..=9).contains(&c.len())
            && c.bytes().all(|b| b.is_ascii_digit())
            && (c == "0" || !c.starts_with('0'))
    });
    if components && prerelease.is_none_or(identifiers) && build.is_none_or(identifiers) {
        return Some("net/fabricmc/loader/impl/util/version/SemanticVersionImpl");
    }
    if crate::runtime::fabric_version::string_version_certain(text) {
        return Some(crate::runtime::fabric_version::STRING_VERSION);
    }
    None
}
pub(crate) fn origin_class(_: &str) -> &'static str {
    MOD_ORIGIN_IMPL
}

/// The `CustomValueImpl$*` class a `FabricExactCustomValue` handle crosses as, picked from the
/// key's first marker (`"obj"`, `"arr"`, `"str"`, `"num"`, `"bool"`, `"null"`).
pub(crate) fn custom_value_class(key: &str) -> &'static str {
    let tag = crate::runtime::split_capture_markers(key)
        .ok()
        .and_then(|markers| markers.first().cloned())
        .and_then(|first| crate::runtime::parse_value_marker(&first).ok());
    match tag {
        Some(Value::Ref(Some(t))) => match t.as_str() {
            "obj" => CUSTOM_VALUE_OBJECT,
            "arr" => CUSTOM_VALUE_ARRAY,
            "str" => CUSTOM_VALUE_STRING,
            "num" => CUSTOM_VALUE_NUMBER,
            "bool" => CUSTOM_VALUE_BOOLEAN,
            _ => CUSTOM_VALUE_NULL,
        },
        _ => CUSTOM_VALUE_NULL,
    }
}

/// What a `FabricExactCustomIter` handle is declared as.
pub(crate) fn custom_iter_types(_: &str) -> &'static [&'static str] {
    &["java/util/Iterator"]
}

/// RFC 6901 JSON Pointer token escaping (`~` -> `~0`, `/` -> `~1`).
fn push_pointer(base: &str, token: &str) -> String {
    let escaped = token.replace('~', "~0").replace('/', "~1");
    format!("{base}/{escaped}")
}

/// Exact `CustomValueImpl$*` handle for one JSON node inside `id`'s `custom` object at RFC 6901
/// `pointer`. Booleans and null are global singletons (`CustomValueImpl.BOOLEAN_TRUE`,
/// `BOOLEAN_FALSE`, `NULL` in Fabric Loader 0.20.1 bytecode); every other value is canonical per
/// `(mod_id, pointer)`.
fn exact_custom_value(id: &str, pointer: &str, value: &serde_json::Value) -> Value {
    match value {
        serde_json::Value::Null => Value::Host(HostRef::of_values(
            HostKind::FabricExactCustomValue,
            &[text("null")],
        )),
        serde_json::Value::Bool(b) => Value::Host(HostRef::of_values(
            HostKind::FabricExactCustomValue,
            &[text("bool"), text(if *b { "true" } else { "false" })],
        )),
        serde_json::Value::Object(_) => Value::Host(HostRef::of_values(
            HostKind::FabricExactCustomValue,
            &[text("obj"), text(id), text(pointer)],
        )),
        serde_json::Value::Array(_) => Value::Host(HostRef::of_values(
            HostKind::FabricExactCustomValue,
            &[text("arr"), text(id), text(pointer)],
        )),
        serde_json::Value::String(_) => Value::Host(HostRef::of_values(
            HostKind::FabricExactCustomValue,
            &[text("str"), text(id), text(pointer)],
        )),
        serde_json::Value::Number(_) => Value::Host(HostRef::of_values(
            HostKind::FabricExactCustomValue,
            &[text("num"), text(id), text(pointer)],
        )),
    }
}

/// Elements of a `FabricExactCustomIter` handle for HotSpot's bridge to materialize as the exact
/// JDK `Collections.unmodifiableList(...).iterator()` or
/// `Collections.unmodifiableMap(linkedHashMap).entrySet().iterator()`.
#[derive(Clone, Debug, PartialEq)]
pub enum FabricExactCustomIterEntries {
    Array(Vec<Value>),
    Object(Vec<(String, Value)>),
}

/// Exact `ClassCastException` thrown by Fabric Loader 0.20.1 `CustomValueImpl.getAs*`.
fn custom_cast_error(actual: &str, target: &str) -> NativeError {
    NativeError::UncaughtException {
        class: "java/lang/ClassCastException".into(),
        message: Some(format!("can't convert {actual} to {target}")),
        frame: None,
    }
}

fn cv_type_enum(name: &str) -> Value {
    Value::Ref(Some(format!(
        "enum/net/fabricmc/loader/api/metadata/CustomValue$CvType/{name}"
    )))
}

/// What a `getCustomValues()` map handle is declared as: it crosses as a carrier of `Map`.
pub(crate) fn custom_values_types(_: &str) -> &'static [&'static str] {
    &["java/util/Map"]
}

/// The map `V1ModMetadata.getCustomValues()` returns for mod `id`: one per metadata, as the
/// field is.
fn custom_values(id: &str) -> Value {
    Value::Host(HostRef::of_values(
        HostKind::FabricExactCustomValues,
        &[text(id)],
    ))
}

/// `Collections.emptyMap()`, which every `BuiltinModMetadata.getCustomValues()` returns: one
/// shared object (`Collections.EMPTY_MAP`), so it has no values. HotSpot's bridge hands a mod
/// the JDK's own `Collections.emptyMap()` for it (realpack-r5b), so `==`, the class and every
/// method are the JDK's.
fn empty_custom_values() -> Value {
    Value::Host(HostRef::of_values(HostKind::FabricExactCustomValues, &[]))
}

/// Whether `value` is `null` or a `java.lang.String` (not a marker of another host object).
fn plain_string_or_null(value: &Value) -> bool {
    match value {
        Value::Ref(None) => true,
        Value::Ref(Some(text)) => crate::runtime::value_class::is_plain_string(text),
        _ => false,
    }
}

/// A custom-values map handle's mod id, `Some(None)` for the shared empty map, `None` for any
/// other value.
fn custom_values_id(value: &Value) -> Option<Option<String>> {
    match strings(value, HostKind::FabricExactCustomValues)?.as_slice() {
        [] => Some(None),
        [id] => Some(Some(id.clone())),
        _ => None,
    }
}

/// `equals` on the map: `Collections$UnmodifiableMap.equals` is `o == this || m.equals(o)`, and
/// `EmptyMap`'s is `AbstractMap`'s, which compares contents. Only the same object is answered.
fn custom_values_equals(
    handle: &HostRef,
    other: &Value,
    _: &mut dyn Nested,
) -> Result<Option<bool>, NativeError> {
    Ok(match other {
        Value::Host(other) if handle.same_object(other) == Some(true) => Some(true),
        _ => None,
    })
}

/// What a `getProvides()` handle is declared as.
pub(crate) fn provides_types(_: &str) -> &'static [&'static str] {
    &["java/util/Collection"]
}

/// The collection `V1ModMetadata.getProvides()` returns for mod `id`: the parser's `ArrayList`
/// of `provides` (document order, every entry `add`ed), wrapped once by the constructor's
/// `Collections.unmodifiableCollection` into a final field (0.20.1 bytecode), so one object per
/// metadata. HotSpot's bridge builds that JDK object from these values (realpack-r6).
fn provides(id: &str, items: &[&str]) -> Value {
    let mut values = vec![text(id)];
    values.extend(items.iter().map(|item| text(item)));
    Value::Host(HostRef::of_values(HostKind::FabricExactProvides, &values))
}

/// `Collections.emptyList()`, which every `BuiltinModMetadata.getProvides()` returns: one
/// shared object, so no values. The bridge hands a mod the JDK's own.
fn empty_provides() -> Value {
    Value::Host(HostRef::of_values(HostKind::FabricExactProvides, &[]))
}

/// realpack-r6: what a `getProvides()` handle crosses as: `Some(None)` for a built-in's shared
/// `Collections.emptyList()`, `Some(Some(items))` for a mod's own collection of `items`, `None`
/// for any other handle.
pub fn fabric_exact_provides(handle: &HostRef) -> Option<Option<Vec<String>>> {
    let values = strings(&Value::Host(handle.clone()), HostKind::FabricExactProvides)?;
    match values.split_first() {
        None => Some(None),
        Some((_, items)) => Some(Some(items.to_vec())),
    }
}

/// A `getProvides()` collection is a JDK object in the JVM; on the host it is only ever itself.
pub(crate) const PROVIDES_METHODS: Methods = Methods {
    equals: custom_values_equals,
    ..loader::OBJECT_METHODS
};

/// realpack-r7: one exact answer of a jar mod's container about its root
/// ([`CONTAINER_PATH_MEMBERS`]). Fabric Loader 0.20.1 opens a jar mod's one code source path as a
/// read-only JDK zip file system (`FileSystemUtil.getJarFileSystem(path, READ_ONLY)`, env
/// `accessMode=readOnly`) and keeps `Collections.singletonList(fs.getRootDirectories().iterator()
/// .next())` in the container's `roots` field. HotSpot's bridge does exactly that, inside the
/// sandbox JVM, over the same bytes (`decaf/rt/sandbox/JarRoots.java`), so the paths a mod gets are
/// `jdk.nio.zipfs.ZipPath`s and every later `Files` call on them is the JDK's own over the jar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FabricExactRoot {
    /// `getRootPaths`, `getRootPath`, `findPath` or `getPath`.
    pub member: String,
    pub id: String,
    /// [`FabricExactMod::jar`].
    pub jar: FabricExactJar,
    /// The name a `findPath` or `getPath` asks for (never `null`: that call is counted).
    pub name: Option<String>,
}

/// What a root handle is declared as, by its member.
pub(crate) fn root_types(key: &str) -> &'static [&'static str] {
    // The key's first marker is the member: `getRootPaths`, `getRootPath`, `findPath`, `getPath`.
    let first = |member: &str| key.starts_with(&format!("{},", crate::runtime::value_marker(&text(member))));
    if first("findPath") {
        &["java/util/Optional"]
    } else if first("getRootPaths") {
        &["java/util/List"]
    } else {
        &["java/nio/file/Path"]
    }
}

/// realpack-r7: whether `value` is an exact `findPath` answer, a handle that already stands for
/// the `Optional` Fabric returns (the interpreter's dispatch wraps any other answer to an
/// `Optional`-declared call in `Optional.of`).
pub(crate) fn is_root_optional(value: &Value) -> bool {
    matches!(value, Value::Host(handle) if handle.kind() == HostKind::FabricExactRoot
        && root_types(handle.key()) == ["java/util/Optional"])
}

/// The handle for `member` of mod `id` over `jar`. A lookup carries its name and `serial`, a
/// number no other answer of the run shares: each call is its own object, as each of Fabric's is
/// (`Optional.of(path)` of a new `root.resolve(..)`). `getRootPaths` and `getRootPath` are the
/// container's one list and its one element, which the bridge keeps per mod.
///
/// wave-1220 P2: a built-in's root ([`FabricJarKind`] other than `Placed`) carries its kind last;
/// a jar mod's handle is as it was.
fn root(member: &str, id: &str, jar: &FabricExactJar, lookup: Option<(&str, u64)>) -> Value {
    let mut values = vec![text(member), text(id), text(&jar.file), text(&jar.shown)];
    if let Some((name, serial)) = lookup {
        values.push(text(name));
        values.push(text(&serial.to_string()));
    }
    if jar.kind != FabricJarKind::Placed {
        values.push(text(jar.kind.as_str()));
    }
    Value::Host(HostRef::of_values(HostKind::FabricExactRoot, &values))
}

/// realpack-r7: what a root handle stands for, or `None` for any other handle.
pub fn fabric_exact_root(handle: &HostRef) -> Option<FabricExactRoot> {
    let values = strings(&Value::Host(handle.clone()), HostKind::FabricExactRoot)?;
    let lookup = |member: &str| member == "findPath" || member == "getPath";
    // A built-in's kind is last (`root`); `Placed` is never written there.
    let (values, kind) = match values.as_slice() {
        [member, _, _, _, kind] | [member, _, _, _, _, _, kind]
            if (values.len() == 7) == lookup(member) =>
        {
            let kind = FabricJarKind::parse(kind).filter(|k| *k != FabricJarKind::Placed)?;
            (&values[..values.len() - 1], kind)
        }
        _ => (values.as_slice(), FabricJarKind::Placed),
    };
    let jar = |file: &String, shown: &String| FabricExactJar {
        file: file.clone(),
        shown: shown.clone(),
        kind,
    };
    match values {
        [member, id, file, shown] if member == "getRootPaths" || member == "getRootPath" => {
            Some(FabricExactRoot {
                member: member.clone(),
                id: id.clone(),
                jar: jar(file, shown),
                name: None,
            })
        }
        [member, id, file, shown, name, _serial] if lookup(member) => Some(FabricExactRoot {
            member: member.clone(),
            id: id.clone(),
            jar: jar(file, shown),
            name: Some(name.clone()),
        }),
        _ => None,
    }
}

/// The map's `toString` and `hashCode` read its contents (present values, in `HashMap` order):
/// counted.
pub(crate) const CUSTOM_VALUES_METHODS: Methods = Methods {
    equals: custom_values_equals,
    ..loader::OBJECT_METHODS
};

/// wave-1220 P2: a name whose `findPath` on the `java` container stays inside the JDK install
/// and that the JDK can encode: relative, no `.` or `..` segment, no NUL or U+FFFD (which may
/// stand for a lone surrogate). `java.home.resolve(name)` then names a path under the folder;
/// `JarRoots` answers `Optional.empty()` where it does not exist. Any other name is counted.
fn java_home_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('/')
        && !name.contains(['\0', '\u{FFFD}'])
        && name
            .split('/')
            .all(|segment| segment != "." && segment != "..")
}

fn text(value: &str) -> Value {
    Value::Ref(Some(value.to_owned()))
}

fn strings(value: &Value, kind: HostKind) -> Option<Vec<String>> {
    match value {
        Value::Host(handle) if handle.kind() == kind => handle
            .values()?
            .into_iter()
            .map(|value| match value {
                Value::Ref(Some(text)) => Some(text),
                _ => None,
            })
            .collect(),
        _ => None,
    }
}

const BUILTIN_TAG: &str = "builtin";

/// The metadata of mod `id`: one object per container, as `ModContainerImpl.info` is. `builtin`
/// picks `BuiltinMetadataWrapper` over `V1ModMetadata` as its class.
pub(crate) fn metadata(id: &str, builtin: bool) -> Value {
    let values = if builtin {
        vec![text(id), text(BUILTIN_TAG)]
    } else {
        vec![text(id)]
    };
    Value::Host(HostRef::of_values(HostKind::FabricExactMetadata, &values))
}

/// Whether a metadata handle is a `BuiltinMetadataWrapper` (the `builtin` tag of [`metadata`]).
fn metadata_is_builtin(value: &Value) -> bool {
    strings(value, HostKind::FabricExactMetadata)
        .is_some_and(|parts| parts.get(1).map(String::as_str) == Some(BUILTIN_TAG))
}

fn metadata_id(value: &Value) -> Option<String> {
    strings(value, HostKind::FabricExactMetadata)?
        .into_iter()
        .next()
}

/// The origin of mod `id`: `[id, kind, first, second, known]`, where `PATH` holds its path and
/// `""`, and `NESTED` its parent and entry; `known` is `"1"` when `second` is an answer and `""`
/// when it is not (an uncertain nested entry). The id keeps two containers' origins apart.
pub(crate) fn origin(id: &str, origin: &FabricExactOrigin) -> Value {
    let (kind, first, second) = match origin {
        FabricExactOrigin::Path(path) => ("PATH", path.as_str(), Some("")),
        FabricExactOrigin::Nested { parent, entry } => {
            ("NESTED", parent.as_str(), entry.as_deref())
        }
    };
    Value::Host(HostRef::of_values(
        HostKind::FabricExactOrigin,
        &[
            text(id),
            text(kind),
            text(first),
            text(second.unwrap_or("")),
            text(if second.is_some() { "1" } else { "" }),
        ],
    ))
}

/// An origin handle's kind, first part, and second part where it is known.
fn origin_parts(value: &Value) -> Option<(String, String, Option<String>)> {
    match strings(value, HostKind::FabricExactOrigin)?.as_slice() {
        [_, kind, first, second, known] => Some((
            kind.clone(),
            first.clone(),
            (known == "1").then(|| second.clone()),
        )),
        _ => None,
    }
}

/// `ModOriginImpl.toString`: a `PATH` origin's paths joined with `File.pathSeparator` (one path
/// here), a `NESTED` one's `String.format("%s:%s", parentModId, parentSubLocation)`.
fn origin_text(handle: &HostRef, _: &mut dyn Nested) -> Result<Option<String>, NativeError> {
    Ok(origin_string(&Value::Host(handle.clone())))
}

fn origin_string(origin: &Value) -> Option<String> {
    let (kind, first, second) = origin_parts(origin)?;
    match kind.as_str() {
        "PATH" => Some(first),
        "NESTED" => second.map(|second| format!("{first}:{second}")),
        _ => None,
    }
}

/// `V1ModMetadata` keeps `Object`'s `toString`, `hashCode` and `equals`. On HotSpot the JVM
/// answers them on the shim object; a host-side `toString` or identity hash is counted.
pub(crate) const METADATA_METHODS: Methods = loader::OBJECT_METHODS;
pub(crate) const ORIGIN_METHODS: Methods = Methods {
    to_string: origin_text,
    ..loader::OBJECT_METHODS
};

/// The two JDK list shapes that Fabric Loader 0.20.1 hands out. The child's capacity
/// is the number of candidate ids before the loader skips missing containers.
#[derive(Debug, PartialEq)]
pub enum FabricExactModList {
    All(Vec<Value>),
    Contained {
        entries: Vec<Value>,
        capacity: usize,
    },
}

/// What [`StdHost::fabric_exact_crossing`] knows of a call the exact loader answers.
#[derive(Clone, Debug, PartialEq)]
pub enum FabricExactCrossing {
    /// The call answers this.
    Answer(Value),
    /// The call makes a new object of the JDK's over Loader's own.
    Fresh,
    /// `getEntrypointContainers`: the list holds exactly these, and no entrypoint is made.
    Containers(Vec<Value>),
    /// A new iterator, at its start, over this list of Loader's containers.
    Walk(Value),
    /// The JDK then looks the name up in Loader's own zip file system over this jar. It opens the
    /// jar after the host answers, and that can still fail.
    Opens(FabricExactRoot),
}

/// The lists that proven `getEntrypointContainers` crossings handed out, and what each held.
/// A list or an iterator says nothing about where it came from, so
/// [`StdHost::fabric_containers_crossing`] answers only for these.
#[derive(Debug, Default)]
pub struct FabricContainerLists(Vec<(Value, Vec<Value>)>);

impl FabricContainerLists {
    fn held(&self, list: &Value) -> Option<&[Value]> {
        self.0
            .iter()
            .find(|(kept, _)| kept == list)
            .map(|(_, held)| held.as_slice())
    }
}

impl StdHost {
    /// Turn on HotSpot's exact Fabric Loader 0.20.1 answers for these mods (keyed by mod id),
    /// and off the interpreter's 0.19.5 ones for every other container (module docs).
    pub fn set_exact_fabric_mods(&mut self, mods: BTreeMap<String, FabricExactMod>) {
        self.fabric_exact = Some(mods);
        self.fabric_exact_children.clear();
        self.fabric_exact_containing.clear();
    }

    /// Mod code was handed the map in which Fabric Loader keeps its entrypoints, and can change it
    /// at any time. HotSpot's own entrypoint queries read that map (`LoaderStorage.java`). A query
    /// that reaches this host by another way is counted from here on.
    pub fn expose_fabric_entrypoint_storage(&mut self) {
        self.fabric_entrypoint_storage_exposed = true;
    }

    /// Install only the child id lists returned by the real resolver for this selection.
    /// A missing row never means a childless container.
    pub fn set_exact_fabric_children(&mut self, children: BTreeMap<String, Vec<String>>) {
        self.fabric_exact_children = children;
    }

    /// Install each selected mod's `ModContainerImpl.parentModId` as the real resolver has it,
    /// `None` for a mod nested in none. A missing row never means a root.
    pub fn set_exact_fabric_containing(&mut self, containing: BTreeMap<String, Option<String>>) {
        self.fabric_exact_containing = containing;
    }

    /// Hand over HotSpot's `RealResolver`-verified builtin versions (`java` -> `"25"`,
    /// `minecraft` -> `"26.3"`), enabling exact `BuiltinMetadataWrapper` metadata and
    /// `FabricLoader#getRawGameVersion()` without touching game-side `game_version`.
    pub fn set_exact_fabric_builtins(&mut self, builtins: BTreeMap<String, String>) {
        self.fabric_exact_builtins = builtins;
    }

    /// wave-1220 P2: the root jars of the built-in containers that are not exact mods (`java`,
    /// and `minecraft` on a server launch), keyed by id ([`FabricJarKind`]). `fabricloader` and
    /// `mixinextras` carry theirs on their exact mod ([`FabricExactMod::with_jar`]).
    pub fn set_fabric_builtin_roots(&mut self, roots: BTreeMap<String, FabricExactJar>) {
        self.fabric_builtin_roots = roots;
    }

    /// Integration 1220a: take built-in `id`'s root back, so every root member on it is counted
    /// again. `decaf-hotspot` withdraws `minecraft`'s names root where it cannot prove the launch
    /// runs the game jar the names were taken from. Returns the root it held, if any.
    pub fn withdraw_fabric_builtin_root(&mut self, id: &str) -> Option<FabricExactJar> {
        self.fabric_builtin_roots.remove(id)
    }

    /// realpack-r9: paths of the presented install that hold files the file model does not
    /// (`docs/hotspot/fabric.md`, "The presented install"): the mod jars in `/horizon/game/mods` and
    /// Fabric's `/horizon/game/.fabric` tree, where the real loader keeps its extracted
    /// Jar-in-Jar copies. Each is marked unknown (`?unknown-path:`, as a counted call that may
    /// have created it marks a path), so a default-file-system call naming it, or anything
    /// below it, or listing a directory above it, is counted: never answered "absent" and never
    /// written as if it were. `path` is canonical and absolute.
    pub fn mark_presented_paths_unknown<'a>(&mut self, paths: impl IntoIterator<Item = &'a str>) {
        for path in paths {
            self.io_paths
                .insert(format!("?unknown-path:{path}"), path.to_owned());
        }
    }

    pub(crate) fn fabric_exact_mode(&self) -> bool {
        self.fabric_exact.is_some()
    }

    /// [`Self::fabric_exact_mode`], for the HotSpot bridge.
    pub fn exact_fabric_loader(&self) -> bool {
        self.fabric_exact_mode()
    }

    /// `FabricLoader.isModLoaded(id)` under the exact loader, from a mod thread: the answer
    /// `exact_loader_call` gives dispatch, or `None` without the real selection. The mod list is
    /// complete before any mod code runs.
    pub fn exact_mod_loaded(&self, id: Option<&str>) -> Option<bool> {
        self.fabric_exact_mode()
            .then(|| id.is_some_and(|id| self.fabric_mod_present(id)))
    }

    /// The container `getModContainer(id)` finds, as the index of its row in
    /// [`Self::exact_mod_rows`], or `None` when the mod is not loaded.
    pub fn exact_container_row(&self, rows: &[FabricModRow], id: &str) -> Option<usize> {
        if !self.fabric_mod_present(id) {
            return None;
        }
        let container = self.fabric_container(id);
        rows.iter().position(|row| row.container == container)
    }

    /// Every mod of the real selection with the objects its container hands out, for the threads
    /// that cannot ask the model. Empty without the exact loader. What the model would count for a
    /// mod is `None` here.
    pub fn exact_mod_rows(&self) -> Vec<FabricModRow> {
        let Some(exact) = &self.fabric_exact else {
            return vec![];
        };
        let mut containers = self.fabric_containers();
        for id in exact.keys().filter(|id| self.fabric_mod_present(id)) {
            let container = self.fabric_container(id);
            if !containers.contains(&container) {
                containers.push(container);
            }
        }
        let friendly = MethodRef {
            owner: "net/fabricmc/loader/api/Version".into(),
            name: "getFriendlyString".into(),
            descriptor: "()Ljava/lang/String;".into(),
        };
        let row = |container: Value| {
            let id = loader::container_id(&container)?;
            let (builtin, version) = match self.exact_mod(&id) {
                Some(exact) => (Some(false), exact.document["version"].as_str()),
                None => {
                    let builtin = self.id_only_metadata_class(&id);
                    let version = (builtin == Some(true))
                        .then(|| self.fabric_exact_builtins.get(&id).map(String::as_str))
                        .flatten();
                    (builtin, version)
                }
            };
            let version = version
                .and_then(|text| exact_version(&id, text))
                .and_then(|value| {
                    match crate::runtime::fabric_version::instance_call(&friendly, &value, &[]) {
                        crate::runtime::fabric_version::Call::Answer(Ok(Value::Ref(Some(text)))) => {
                            Some((value, text))
                        }
                        _ => None,
                    }
                });
            Some(FabricModRow {
                container,
                metadata: builtin.map(|builtin| metadata(&id, builtin)),
                version,
            })
        };
        containers.into_iter().filter_map(row).collect()
    }

    fn exact_mod(&self, id: &str) -> Option<&FabricExactMod> {
        self.fabric_exact.as_ref()?.get(id)
    }

    /// The version text a container's `toString` may show (`"%s %s"` of the id and
    /// `info.getVersion()`): only an exact mod's, in exact mode, and only where the version's
    /// `toString` is surely the text as written ([`fabric_version_display_class`]). Any other
    /// container's `toString` is counted.
    pub(crate) fn exact_container_version(&self, id: &str) -> Option<Option<String>> {
        self.fabric_exact.as_ref().map(|mods| {
            mods.get(id)
                .and_then(|exact| exact.document["version"].as_str())
                .or_else(|| {
                    BUILTIN_WRAPPED_IDS
                        .contains(&id)
                        .then(|| self.fabric_exact_builtins.get(id).map(String::as_str))
                        .flatten()
                })
                .filter(|text| fabric_version_display_class(text).is_some())
                .map(str::to_owned)
        })
    }

    /// Answer a call whose receiver is a container (exact mode only), an exact metadata or an
    /// exact origin, or `None` for any other call.
    pub(crate) fn fabric_exact_instance(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        args: &[Value],
    ) -> Option<Result<Value, NativeError>> {
        if let Some(id) = metadata_id(receiver) {
            let builtin = metadata_is_builtin(receiver);
            return Some(self.exact_metadata_call(r, &id, builtin, args));
        }
        if let Some(parts) = origin_parts(receiver) {
            return Some(self.exact_origin_call(r, parts));
        }
        if let Some(id) = custom_values_id(receiver) {
            return Some(self.exact_custom_values_call(r, id.as_deref(), args));
        }
        if let Some(parts) = strings(receiver, HostKind::FabricExactCustomValue) {
            return Some(self.exact_custom_value_call(r, receiver, &parts, args));
        }
        if self.fabric_exact_mode()
            && matches!(receiver, Value::Host(h) if h.kind() == HostKind::FabricLoaderInstance)
            && LOADER_OWNERS.contains(&r.owner.as_str())
            && let Some(answer) = self.exact_loader_call(r, args)
        {
            return Some(answer);
        }
        if !self.fabric_exact_mode() || !CONTAINER_OWNERS.contains(&r.owner.as_str()) {
            return None;
        }
        let id = loader::container_id(receiver)?;
        Some(match (r.name.as_str(), r.descriptor.as_str()) {
            (
                "getMetadata",
                "()Lnet/fabricmc/loader/api/metadata/ModMetadata;"
                | "()Lnet/fabricmc/loader/impl/metadata/LoaderModMetadata;",
            )
            | (
                "getInfo",
                "()Lnet/fabricmc/loader/impl/metadata/LoaderModMetadata;"
                | "()Lnet/fabricmc/loader/metadata/LoaderModMetadata;",
            ) => match self.exact_container_metadata(&id) {
                Some(metadata) => Ok(metadata),
                None => self.unknown_host_call(r),
            },
            ("getContainedMods", "()Ljava/util/Collection;") if args.is_empty() => {
                match self.exact_contained_mods(&id) {
                    Some((_, 0)) => Ok(self.unmodifiable_from(
                        "java/util/Collections",
                        "emptyList",
                        "list",
                        vec![],
                    )),
                    Some((entries, _)) => Ok(self.fresh_list(entries)),
                    None => self.unknown_host_call(r),
                }
            }
            ("getContainingMod", "()Ljava/util/Optional;") if args.is_empty() => {
                match self.exact_containing_mod(&id) {
                    Some(answer) => Ok(answer),
                    None => self.unknown_host_call(r),
                }
            }
            ("getOrigin", "()Lnet/fabricmc/loader/api/metadata/ModOrigin;") => {
                match self.exact_mod(&id).and_then(|exact| exact.origin.clone()) {
                    Some(exact) => Ok(origin(&id, &exact)),
                    None => self.unknown_host_call(r),
                }
            }
            (name, _) if CONTAINER_PATH_MEMBERS.contains(&name) => {
                match self.exact_root(&id, r, args) {
                    Some(answer) => Ok(answer),
                    None => self.unknown_host_call(r),
                }
            }
            _ => return None,
        })
    }

    /// The metadata object container `id` holds, or `None` where its class is not certain.
    fn exact_container_metadata(&self, id: &str) -> Option<Value> {
        let builtin = match self.exact_mod(id) {
            Some(_) => false,
            None => self.id_only_metadata_class(id)?,
        };
        Some(metadata(id, builtin))
    }

    /// Whether the exact loader answers `r` from what it holds: no count, no exception, no
    /// refusal, and nothing of a mod's or the game's run. Asked before the call and changes
    /// nothing. `None` says only that this could not be shown, for a call that may well be
    /// answered.
    ///
    /// It covers what the HotSpot bridge asks about (`bridge/prelaunch_hold.rs`), each member on
    /// the receiver kind that stands for Loader's own object. A list, an iterator and an entrypoint
    /// container are [`Self::fabric_containers_crossing`]'s. An answer other than
    /// [`FabricExactCrossing::Answer`] is checked by [`Self::fabric_crossing_answered`].
    pub fn fabric_exact_crossing(
        &self,
        r: &MethodRef,
        receiver: Option<&Value>,
        args: &[Value],
    ) -> Option<FabricExactCrossing> {
        use FabricExactCrossing::{Answer, Containers, Fresh, Opens};
        if !self.fabric_exact_mode() {
            return None;
        }
        let owner = r.owner.as_str();
        let member = (r.name.as_str(), r.descriptor.as_str());
        let Some(receiver) = receiver else {
            return match (owner, member, args) {
                (
                    "net/fabricmc/loader/api/FabricLoader",
                    ("getInstance", "()Lnet/fabricmc/loader/api/FabricLoader;"),
                    [],
                ) => Some(host_fabric_runtime::loader()),
                (_, ("INSTANCE", _), []) => host_fabric_runtime::loader_static_field(r, true),
                (
                    crate::runtime::fabric_version::PREDICATE,
                    (
                        "parse",
                        "(Ljava/lang/String;)Lnet/fabricmc/loader/api/metadata/version/VersionPredicate;",
                    ),
                    _,
                ) => crate::runtime::fabric_version::parse_unbounded(args),
                _ => None,
            }
            .map(Answer);
        };
        let Value::Host(handle) = receiver else {
            return None;
        };
        match handle.kind() {
            HostKind::FabricLoaderInstance if LOADER_OWNERS.contains(&owner) => {
                match (member, args) {
                    (("isModLoaded", "(Ljava/lang/String;)Z"), [Value::Ref(id)]) => {
                        let present = id.as_ref().is_some_and(|id| self.fabric_mod_present(id));
                        Some(Answer(Value::Int(i32::from(present))))
                    }
                    (
                        ("getModContainer", "(Ljava/lang/String;)Ljava/util/Optional;"),
                        [Value::Ref(id)],
                    ) => Some(Answer(match id {
                        Some(id) if self.fabric_mod_present(id) => {
                            optional_wrap(self.fabric_container(id))
                        }
                        _ => empty_optional(),
                    })),
                    (("getAllMods", "()Ljava/util/Collection;"), []) => Some(Fresh),
                    (
                        (
                            "getEntrypointContainers",
                            "(Ljava/lang/String;Ljava/lang/Class;)Ljava/util/List;",
                        ),
                        [Value::Ref(Some(kind)), requested],
                    ) => self.exact_containers(kind, requested).map(Containers),
                    (("getEnvironmentType", "()Lnet/fabricmc/api/EnvType;"), []) => {
                        host_fabric_runtime::env_type(&self.environment_type).map(Answer)
                    }
                    (("isDevelopmentEnvironment", "()Z"), []) => {
                        Some(Answer(Value::Int(i32::from(self.development_environment))))
                    }
                    (("getGameDir", "()Ljava/nio/file/Path;"), []) => {
                        Some(Answer(path_value("/horizon/game")))
                    }
                    (("getConfigDir", "()Ljava/nio/file/Path;"), []) => {
                        Some(Answer(path_value("/horizon/game/config")))
                    }
                    _ => None,
                }
            }
            HostKind::FabricModContainer if CONTAINER_OWNERS.contains(&owner) => {
                let id = loader::container_id(receiver)?;
                match (member, args) {
                    (("getMetadata", "()Lnet/fabricmc/loader/api/metadata/ModMetadata;"), []) => {
                        self.exact_container_metadata(&id).map(Answer)
                    }
                    (("getOrigin", "()Lnet/fabricmc/loader/api/metadata/ModOrigin;"), []) => {
                        let held = self.exact_mod(&id)?.origin.as_ref()?;
                        Some(Answer(origin(&id, held)))
                    }
                    (("findPath", _), _) => {
                        let (jar, name) = self.exact_root_jar(&id, r, args)?;
                        // `java`'s root is a folder: Decaf refuses a name the JDK install has.
                        (jar.kind != FabricJarKind::JavaHome).then(|| {
                            Opens(FabricExactRoot {
                                member: r.name.clone(),
                                id,
                                jar,
                                name: name.map(str::to_owned),
                            })
                        })
                    }
                    _ => None,
                }
            }
            HostKind::FabricExactMetadata => self
                .exact_metadata_answer(
                    r,
                    &metadata_id(receiver)?,
                    metadata_is_builtin(receiver),
                    args,
                )
                .map(Answer),
            HostKind::FabricExactOrigin if ORIGIN_OWNERS.contains(&owner) => match (member, args) {
                (("toString", "()Ljava/lang/String;"), []) => {
                    origin_string(receiver).map(|shown| Answer(text(&shown)))
                }
                _ => None,
            },
            HostKind::FabricExactCustomValue if CUSTOM_VALUE_OWNERS.contains(&owner) => {
                let parts = strings(receiver, HostKind::FabricExactCustomValue)?;
                let [tag, id, pointer] = parts.as_slice() else {
                    return None;
                };
                if tag != "obj" {
                    return None;
                }
                match (member, args) {
                    (
                        ("getType", "()Lnet/fabricmc/loader/api/metadata/CustomValue$CvType;"),
                        [],
                    ) => Some(Answer(cv_type_enum("OBJECT"))),
                    (
                        (
                            "getAsObject",
                            "()Lnet/fabricmc/loader/api/metadata/CustomValue$CvObject;",
                        ),
                        [],
                    ) => Some(Answer(receiver.clone())),
                    // The bridge fills it from this node.
                    (("iterator", "()Ljava/util/Iterator;"), []) => self
                        .exact_mod(id)?
                        .document
                        .get("custom")?
                        .pointer(pointer)?
                        .is_object()
                        .then_some(Fresh),
                    _ => None,
                }
            }
            HostKind::FabricVersion | HostKind::FabricAnyVersionPredicate => {
                match crate::runtime::fabric_version::instance_call(r, receiver, args) {
                    crate::runtime::fabric_version::Call::Answer(Ok(value)) => Some(Answer(value)),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// What `EntrypointStorage.getEntrypointContainers` (0.20.1, offsets 22-194) puts in its new
    /// list, in order. It calls `Entry.getOrCreate`, so a mod's code, only for an entry with
    /// `isOptional()`. That is an `OldEntry`, which `addDeprecated` makes for
    /// `getOldInitializers()` alone: empty but for `V0ModMetadata`. So `None` unless every mod's
    /// metadata is schema 1 or a built-in's, and once a mod holds the map itself. The type is
    /// only kept in the container.
    fn exact_containers(&self, kind: &str, requested: &Value) -> Option<Vec<Value>> {
        let requested = match requested {
            Value::Ref(None) => None,
            class => Some(host_class::class_name(class)?.to_owned()),
        };
        if self.fabric_entrypoint_storage_exposed || !self.no_schema_0_mod() {
            return None;
        }
        self.fabric_entrypoints(kind)
            .into_iter()
            .enumerate()
            .map(|(ordinal, (class, provider))| {
                self.fabric_mod_present(&provider).then(|| {
                    host_fabric_runtime::entrypoint_container(
                        &host_fabric_runtime::ContainerParts {
                            kind: kind.to_owned(),
                            class,
                            provider,
                            ordinal,
                            requested: requested.clone(),
                        },
                    )
                })
            })
            .collect()
    }

    /// Whether each mod's metadata is known not to be a `V0ModMetadata`.
    fn no_schema_0_mod(&self) -> bool {
        let schema_1 = |exact: &FabricExactMod| {
            exact
                .document
                .get("schemaVersion")
                .and_then(serde_json::Value::as_i64)
                == Some(1)
        };
        self.fabric_exact
            .as_ref()
            .is_some_and(|mods| mods.values().all(schema_1))
            && self.fabric_containers().iter().all(|container| {
                loader::container_id(container).is_some_and(|id| {
                    self.exact_mod(&id).is_some() || self.id_only_metadata_class(&id).is_some()
                })
            })
    }

    /// What the host holds as `list`, if it is of the class 0.20.1 answers for `held`:
    /// `Collections.emptyList()` for a key without entries, and otherwise an `ArrayList`.
    fn container_list_holds(&self, list: &Value, held: &[Value]) -> bool {
        let class = if held.is_empty() {
            "java/util/Collections$EmptyList"
        } else {
            "java/util/ArrayList"
        };
        matches!(list, Value::Host(handle)
            if handle.kind() == HostKind::Collection
                && handle.class() == Some(class)
                && self.mutable_collections.get(handle.key()).map(Vec::as_slice) == Some(held))
    }

    /// Where `iterator` stands in a list of `lists`, and what that list still holds.
    fn container_walk<'a>(
        &self,
        lists: &'a FabricContainerLists,
        iterator: &Value,
    ) -> Option<(&'a [Value], usize)> {
        let Value::Host(handle) = iterator else {
            return None;
        };
        if handle.kind() != HostKind::Iterator {
            return None;
        }
        let entry = self.iterators.get(handle.key())?;
        // `Collections.emptyList()` has one iterator for all, which has no list of its own.
        let (list, held) = if handle.key() == crate::runtime::host_iterator::EMPTY_ITERATOR {
            lists
                .0
                .iter()
                .find(|(_, held)| held.is_empty())
                .map(|(list, held)| (list, held.as_slice()))?
        } else {
            let list = entry.origin.as_ref()?;
            (list, lists.held(list)?)
        };
        (entry.values == held && self.container_list_holds(list, held))
            .then_some((held, entry.index))
    }

    /// [`Self::fabric_exact_crossing`] for the walk over `getEntrypointContainers`' list, and
    /// `getProvider` of what it holds. The receiver must come from one of `lists`, which must still
    /// hold what it did: another list, iterator or container can be a mod's, whatever its kind.
    pub fn fabric_containers_crossing(
        &self,
        lists: &FabricContainerLists,
        r: &MethodRef,
        receiver: Option<&Value>,
        args: &[Value],
    ) -> Option<FabricExactCrossing> {
        use FabricExactCrossing::{Answer, Walk};
        let receiver = receiver.filter(|_| self.fabric_exact_mode() && args.is_empty())?;
        match (r.owner.as_str(), r.name.as_str(), r.descriptor.as_str()) {
            ("java/util/List", "iterator", "()Ljava/util/Iterator;") => {
                let held = lists.held(receiver)?;
                self.container_list_holds(receiver, held)
                    .then(|| Walk(receiver.clone()))
            }
            ("java/util/Iterator", "hasNext", "()Z") => {
                let (held, index) = self.container_walk(lists, receiver)?;
                Some(Answer(Value::Int(i32::from(index < held.len()))))
            }
            // Past the end it throws.
            ("java/util/Iterator", "next", "()Ljava/lang/Object;") => {
                let (held, index) = self.container_walk(lists, receiver)?;
                held.get(index).cloned().map(Answer)
            }
            // `EntrypointContainerImpl.getProvider` reads its final `entry`, and `NewEntry` its
            // final `mod`, so what became of the list does not matter.
            (
                "net/fabricmc/loader/api/entrypoint/EntrypointContainer",
                "getProvider",
                "()Lnet/fabricmc/loader/api/ModContainer;",
            ) if lists.0.iter().any(|(_, held)| held.contains(receiver)) => {
                let parts = host_fabric_runtime::entrypoint_container_parts(receiver)?;
                self.fabric_mod_present(&parts.provider)
                    .then(|| Answer(self.fabric_container(&parts.provider)))
            }
            _ => None,
        }
    }

    /// Whether `answer`, the host value a call gave (`None` for anything else), is what `said`
    /// foretold. A list that is becomes one of `lists`.
    pub fn fabric_crossing_answered(
        &self,
        lists: &mut FabricContainerLists,
        said: &FabricExactCrossing,
        answer: Option<&Value>,
    ) -> bool {
        use FabricExactCrossing::{Answer, Containers, Fresh, Opens, Walk};
        let Some(answer) = answer else {
            return *said == Fresh;
        };
        match said {
            Answer(said) => answer == said,
            Fresh => true,
            Containers(said) => {
                let exact = self.container_list_holds(answer, said);
                if exact && lists.held(answer).is_none() {
                    lists.0.push((answer.clone(), said.clone()));
                }
                exact
            }
            Walk(list) => {
                let empty = lists.held(list).is_some_and(<[Value]>::is_empty);
                let own = matches!(answer, Value::Host(handle)
                    if (handle.key() == crate::runtime::host_iterator::EMPTY_ITERATOR) == empty
                        && (empty
                            || self.iterators.get(handle.key()).and_then(|e| e.origin.as_ref())
                                == Some(list)));
                own && self
                    .container_walk(lists, answer)
                    .is_some_and(|(_, index)| index == 0)
            }
            Opens(root) => {
                matches!(answer, Value::Host(handle)
                    if fabric_exact_root(handle).as_ref() == Some(root))
            }
        }
    }

    /// ModContainerImpl.getContainedMods (0.20.1, offsets 16-96) resolves each candidate
    /// id through getModContainer, retaining order, duplicates and alias identity.
    fn exact_contained_mods(&self, id: &str) -> Option<(Vec<Value>, usize)> {
        let ids = self.fabric_exact_children.get(id)?;
        let entries = ids
            .iter()
            .filter(|child| self.fabric_mod_present(child))
            .map(|child| self.fabric_container(child))
            .collect();
        Some((entries, ids.len()))
    }

    /// ModContainerImpl.getContainingMod (0.20.1, offsets 0-23): `Optional.empty()` for a null
    /// `parentModId`, else `FabricLoaderImpl.getModContainer(parentModId)`. `None` where the
    /// resolver gave no row for this container.
    fn exact_containing_mod(&self, id: &str) -> Option<Value> {
        Some(match self.fabric_exact_containing.get(id)? {
            Some(parent) if self.fabric_mod_present(parent) => {
                optional_wrap(self.fabric_container(parent))
            }
            _ => empty_optional(),
        })
    }

    /// Check both the producing route and the host result before materializing a JDK
    /// list. An arbitrary host collection of loader objects may be a live view.
    pub fn fabric_exact_mod_list(
        &self,
        r: &MethodRef,
        receiver: &Value,
        answer: &Value,
    ) -> Option<FabricExactModList> {
        let Value::Host(list) = answer else {
            return None;
        };
        if !self.fabric_exact_mode()
            || r.descriptor != "()Ljava/util/Collection;"
            || list.kind() != HostKind::Collection
        {
            return None;
        }
        match r.name.as_str() {
            "getAllMods"
                if LOADER_OWNERS.contains(&r.owner.as_str())
                    && matches!(receiver, Value::Host(h) if h.kind() == HostKind::FabricLoaderInstance)
                    && list.class()
                        == Some("java/util/Collections$UnmodifiableRandomAccessList") =>
            {
                let source = self.unmodifiable_collections.get(list.key())?.as_ref()?;
                let entries = self.fabric_containers();
                (self.mutable_collections.get(source)? == &entries)
                    .then_some(FabricExactModList::All(entries))
            }
            "getContainedMods" if CONTAINER_OWNERS.contains(&r.owner.as_str()) => {
                let (entries, capacity) =
                    self.exact_contained_mods(&loader::container_id(receiver)?)?;
                let class = if capacity == 0 {
                    "java/util/Collections$EmptyList"
                } else {
                    "java/util/ArrayList"
                };
                (list.class() == Some(class)
                    && self.mutable_collections.get(list.key())? == &entries)
                    .then_some(FabricExactModList::Contained { entries, capacity })
            }
            _ => None,
        }
    }

    /// Exact answers for `FabricLoader` (both `net/fabricmc/loader/api/FabricLoader` and legacy
    /// `net/fabricmc/loader/FabricLoader` / `FabricLoaderImpl`) backed by the real Fabric Loader
    /// 0.20.1 selection on HotSpot (`fabric_exact_mode()`).
    fn exact_loader_call(
        &mut self,
        r: &MethodRef,
        args: &[Value],
    ) -> Option<Result<Value, NativeError>> {
        match (r.name.as_str(), r.descriptor.as_str()) {
            ("getRawGameVersion", "()Ljava/lang/String;") if args.is_empty() => self
                .fabric_exact_builtins
                .get("minecraft")
                .cloned()
                .map(|ver| Ok(text(&ver))),
            ("isModLoaded", "(Ljava/lang/String;)Z") => {
                let present = match args.first() {
                    Some(Value::Ref(Some(id))) => self.fabric_mod_present(id),
                    _ => false,
                };
                Some(Ok(Value::Int(present as i32)))
            }
            ("getModContainer", "(Ljava/lang/String;)Ljava/util/Optional;") => {
                let Some(Value::Ref(Some(id))) = args.first() else {
                    // FabricLoaderImpl.getModContainer(null) is Optional.ofNullable(modMap.get(null))
                    // == Optional.empty(), never null.
                    return Some(Ok(empty_optional()));
                };
                if self.fabric_mod_present(id) {
                    let id = id.clone();
                    Some(Ok(optional_wrap(self.fabric_container(&id))))
                } else {
                    Some(Ok(empty_optional()))
                }
            }
            ("getAllMods", "()Ljava/util/Collection;") if args.is_empty() => {
                let containers = self.fabric_containers();
                let source = self.fresh_list(containers);
                Some(Ok(self
                    .unmodifiable_view("list", &source)
                    .expect("fresh list is a host collection")))
            }
            ("getEnvironmentType", "()Lnet/fabricmc/api/EnvType;") if args.is_empty() => {
                Some(Ok(host_fabric_runtime::env_type(&self.environment_type)
                    .unwrap_or(Value::Ref(None))))
            }
            ("isDevelopmentEnvironment", "()Z") if args.is_empty() => {
                Some(Ok(Value::Int(self.development_environment as i32)))
            }
            ("getGameDir", "()Ljava/nio/file/Path;") if args.is_empty() => {
                // calls-r3 review M1: cache the Path singleton like FabricLoaderImpl.gameDir
                // (and lib.rs:18195) so `getGameDir() == getGameDir()` is true.
                static DIR: std::sync::OnceLock<Value> = std::sync::OnceLock::new();
                Some(Ok(DIR.get_or_init(|| path_value("/horizon/game")).clone()))
            }
            ("getGameDirectory", "()Ljava/io/File;") if args.is_empty() => {
                // Fresh File per call, matching `gameDir.toFile()`.
                Some(Ok(path_value("/horizon/game")))
            }
            ("getConfigDir", "()Ljava/nio/file/Path;") if args.is_empty() => {
                // calls-r3 review M1: cache the Path singleton like FabricLoaderImpl.configDir.
                static DIR: std::sync::OnceLock<Value> = std::sync::OnceLock::new();
                Some(Ok(DIR
                    .get_or_init(|| path_value("/horizon/game/config"))
                    .clone()))
            }
            ("getConfigDirectory", "()Ljava/io/File;") if args.is_empty() => {
                // Fresh File per call, matching `configDir.toFile()`.
                Some(Ok(path_value("/horizon/game/config")))
            }
            ("getModsDir", "()Ljava/nio/file/Path;") if args.is_empty() => {
                static DIR: std::sync::OnceLock<Value> = std::sync::OnceLock::new();
                Some(Ok(DIR
                    .get_or_init(|| path_value("/horizon/game/mods"))
                    .clone()))
            }
            ("getModsDirectory", "()Ljava/io/File;") if args.is_empty() => {
                // Fresh File per call, matching `modsDir.toFile()`.
                Some(Ok(path_value("/horizon/game/mods")))
            }
            ("getMappingResolver", "()Lnet/fabricmc/loader/api/MappingResolver;")
                if args.is_empty() =>
            {
                Some(Ok(host_fabric_runtime::mapping_resolver()))
            }
            _ => None,
        }
    }

    /// realpack-r7: an exact mod's root answer ([`FabricExactRoot`]), or `None` (counted): a mod
    /// whose jar Decaf does not hold (the loader's own, a built-in, a container that is not
    /// exact), `getCodeSourcePaths` (the jar's host path), another descriptor, or a `null` name
    /// (Fabric's `findPath` throws its own `NullPointerException`, whose helpful message names a
    /// local variable of the loader's).
    ///
    /// wave-1220 P2: the built-ins too. `fabricloader` and `mixinextras` carry their jar on their
    /// exact mod; `java` and `minecraft` (whose metadata is the game provider's, not an exact mod)
    /// on [`StdHost::set_fabric_builtin_roots`]. `java`'s root is a folder of the default file
    /// system: only `findPath` of a plain relative name is answered ([`java_home_name`]).
    fn exact_root(&mut self, id: &str, r: &MethodRef, args: &[Value]) -> Option<Value> {
        let (jar, name) = self.exact_root_jar(id, r, args)?;
        let lookup = name.map(|name| {
            self.fabric_exact_paths += 1;
            (name, self.fabric_exact_paths)
        });
        Some(root(&r.name, id, &jar, lookup))
    }

    /// The jar and name [`Self::exact_root`] answers with, or `None` for a call it counts. It
    /// changes nothing.
    fn exact_root_jar<'a>(
        &self,
        id: &str,
        r: &MethodRef,
        args: &'a [Value],
    ) -> Option<(FabricExactJar, Option<&'a str>)> {
        let jar = match self.exact_mod(id) {
            Some(exact) => exact.jar.clone()?,
            None => self.fabric_builtin_roots.get(id)?.clone(),
        };
        let member = r.name.as_str();
        if jar.kind == FabricJarKind::JavaHome {
            return match (member, r.descriptor.as_str(), args) {
                (
                    "findPath",
                    "(Ljava/lang/String;)Ljava/util/Optional;",
                    [Value::Ref(Some(name))],
                ) if java_home_name(name) => Some((jar, Some(name.as_str()))),
                _ => None,
            };
        }
        match (member, r.descriptor.as_str(), args) {
            ("getRootPaths", "()Ljava/util/List;", [])
            | ("getRootPath", "()Ljava/nio/file/Path;", []) => Some((jar, None)),
            // A NUL is `ZipPath`'s `InvalidPathException`, and a U+FFFD may stand for a lone
            // surrogate the JDK cannot encode: Fabric throws, so both are counted.
            ("findPath", "(Ljava/lang/String;)Ljava/util/Optional;", [Value::Ref(Some(name))])
            | ("getPath", "(Ljava/lang/String;)Ljava/nio/file/Path;", [Value::Ref(Some(name))])
                if !name.contains(['\0', '\u{FFFD}']) =>
            {
                Some((jar, Some(name.as_str())))
            }
            _ => None,
        }
    }

    /// For a container that is not exact: whether real Fabric's metadata object for it is a
    /// `BuiltinMetadataWrapper` (`Some(true)`) or a `V1ModMetadata` (`Some(false)`), or `None`
    /// when Decaf cannot say. That object's class and id are certain even where its other members
    /// are not (`id_only` in [`Self::exact_metadata_call`]):
    /// - `java` and `minecraft` are game-provider built-ins;
    /// - any other container whose document is schema 1 (the loader's nested `mixinextras`, the Fabric API modules the host provides, a Jar-in-Jar copy with
    ///   two parents) is parsed by `V1ModMetadataParser`, whatever the rest of the document,
    ///   provided its `version` is a non-empty string. Fabric's `VersionParser.parse` throws on a
    ///   missing, non-string or empty `version` ("Version must be a non-empty string!"), so no
    ///   `V1ModMetadata` exists for such a document and its class is not certain.
    fn id_only_metadata_class(&self, id: &str) -> Option<bool> {
        if BUILTIN_WRAPPED_IDS.contains(&id) {
            return Some(true);
        }
        let document = self.fabric_document(id)?;
        (document.get("schemaVersion")?.as_i64()? == 1
            && document.get("id")?.as_str()? == id
            && document
                .get("version")?
                .as_str()
                .is_some_and(|v| !v.is_empty()))
        .then_some(false)
    }

    fn exact_metadata_call(
        &mut self,
        r: &MethodRef,
        id: &str,
        builtin: bool,
        args: &[Value],
    ) -> Result<Value, NativeError> {
        match self.exact_metadata_answer(r, id, builtin, args) {
            Some(value) => Ok(value),
            None => self.unknown_host_call(r),
        }
    }

    /// [`Self::exact_metadata_call`]'s answer, or `None` for a call it counts. It changes nothing,
    /// so [`Self::fabric_exact_crossing`] can ask it before the call.
    fn exact_metadata_answer(
        &self,
        r: &MethodRef,
        id: &str,
        builtin: bool,
        args: &[Value],
    ) -> Option<Value> {
        if !METADATA_OWNERS.contains(&r.owner.as_str()) {
            return None;
        }
        let Some(document) = self.exact_mod(id).map(|exact| exact.document.clone()) else {
            // A container that is not exact: `getId` is its id (`V1ModMetadata.getId`, or the
            // wrapped `BuiltinModMetadata`'s); a built-in's custom values and `provides` are
            // `BuiltinModMetadata` constants. When `set_exact_fabric_builtins` supplied the
            // resolver's verified version for `java`/`minecraft`, its `BuiltinMetadataWrapper`
            // answers the deterministic `BuiltinModMetadata` fields (`getVersion`, `getType`,
            // `getDescription`, `getEnvironment`, `getSchemaVersion`, and `getName` for
            // `minecraft` only; `java`'s `getName` reads `System.getProperty("java.vm.name")`
            // and stays counted).
            let builtin_ver = builtin
                .then(|| self.fabric_exact_builtins.get(id).cloned())
                .flatten();
            return match (r.name.as_str(), r.descriptor.as_str(), args) {
                ("getId", "()Ljava/lang/String;", []) => Some(text(id)),
                ("getType", "()Ljava/lang/String;", []) if builtin_ver.is_some() => {
                    Some(text("builtin"))
                }
                ("getDescription", "()Ljava/lang/String;", []) if builtin_ver.is_some() => {
                    Some(text(""))
                }
                ("getName", "()Ljava/lang/String;", [])
                    if builtin_ver.is_some() && id == "minecraft" =>
                {
                    Some(text("Minecraft"))
                }
                ("getSchemaVersion", "()I", []) if builtin_ver.is_some() => {
                    Some(Value::Int(i32::MAX))
                }
                ("getEnvironment", "()Lnet/fabricmc/loader/api/metadata/ModEnvironment;", [])
                    if builtin_ver.is_some() =>
                {
                    Some(Value::Ref(Some(
                        "enum/net/fabricmc/loader/api/metadata/ModEnvironment/UNIVERSAL".into(),
                    )))
                }
                ("getVersion", "()Lnet/fabricmc/loader/api/Version;", []) => {
                    builtin_ver.as_deref().and_then(|v| exact_version(id, v))
                }
                ("containsCustomValue" | "containsCustomElement", "(Ljava/lang/String;)Z", [_])
                    if builtin =>
                {
                    Some(Value::Int(0))
                }
                (
                    "getCustomValue" | "getCustomElement",
                    "(Ljava/lang/String;)Lnet/fabricmc/loader/api/metadata/CustomValue;",
                    [_],
                ) if builtin => Some(Value::Ref(None)),
                ("getCustomValues", "()Ljava/util/Map;", []) if builtin => {
                    Some(empty_custom_values())
                }
                ("getProvides", "()Ljava/util/Collection;", []) if builtin => {
                    Some(empty_provides())
                }
                _ => None,
            };
        };
        let field = |name: &str| document.get(name);
        match (r.name.as_str(), r.descriptor.as_str(), args) {
            ("getId", "()Ljava/lang/String;", []) => field("id").and_then(|v| v.as_str()).map(text),
            ("getType", "()Ljava/lang/String;", []) => Some(text("fabric")),
            ("getSchemaVersion", "()I", []) => Some(Value::Int(1)),
            // `V1ModMetadata.getName`: `name == null || name.isEmpty() ? id : name`.
            ("getName", "()Ljava/lang/String;", []) => match field("name") {
                None => field("id").and_then(|v| v.as_str()).map(text),
                Some(serde_json::Value::String(name)) if name.is_empty() => {
                    field("id").and_then(|v| v.as_str()).map(text)
                }
                Some(serde_json::Value::String(name)) => Some(text(name)),
                Some(_) => None,
            },
            // The parser starts from `""` and keeps it when the key is absent.
            ("getDescription", "()Ljava/lang/String;", []) => match field("description") {
                None => Some(text("")),
                Some(serde_json::Value::String(description)) => Some(text(description)),
                Some(_) => None,
            },
            ("getEnvironment", "()Lnet/fabricmc/loader/api/metadata/ModEnvironment;", []) => {
                match field("environment") {
                    None => Some("UNIVERSAL"),
                    Some(serde_json::Value::String(side)) => match side.as_str() {
                        "*" => Some("UNIVERSAL"),
                        "client" => Some("CLIENT"),
                        "server" => Some("SERVER"),
                        _ => None,
                    },
                    Some(_) => None,
                }
                .map(|name| {
                    Value::Ref(Some(format!(
                        "enum/net/fabricmc/loader/api/metadata/ModEnvironment/{name}"
                    )))
                })
            }
            // `getCustomValues().containsKey(key)`. The map wraps a `HashMap`, which takes a
            // `null` key and holds none (realpack-r6 NB6: no JSON key is null).
            (
                "containsCustomValue" | "containsCustomElement",
                "(Ljava/lang/String;)Z",
                [Value::Ref(key)],
            ) => match field("custom") {
                None => Some(Value::Int(0)),
                Some(serde_json::Value::Object(custom)) => Some(Value::Int(i32::from(
                    key.as_ref().is_some_and(|key| custom.contains_key(key)),
                ))),
                Some(_) => None,
            },
            // `getCustomValues().get(key)`: `null` for a key `custom` lacks (including `null`),
            // or the exact `CustomValueImpl$*` handle for a present key.
            (
                "getCustomValue" | "getCustomElement",
                "(Ljava/lang/String;)Lnet/fabricmc/loader/api/metadata/CustomValue;",
                [Value::Ref(key)],
            ) => match field("custom") {
                None => Some(Value::Ref(None)),
                Some(serde_json::Value::Object(custom)) => match key {
                    None => Some(Value::Ref(None)),
                    Some(key) => match custom.get(key) {
                        None => Some(Value::Ref(None)),
                        Some(val) => Some(exact_custom_value(id, &push_pointer("", key), val)),
                    },
                },
                Some(_) => None,
            },
            ("getCustomValues", "()Ljava/util/Map;", []) => match field("custom") {
                None | Some(serde_json::Value::Object(_)) => Some(custom_values(id)),
                Some(_) => None,
            },
            // realpack-r6: `V1ModMetadataParser` adds each `provides` string to an `ArrayList`
            // (none without the key); anything but strings fails the parse, so never reaches here.
            ("getProvides", "()Ljava/util/Collection;", []) => match field("provides") {
                None => Some(provides(id, &[])),
                Some(serde_json::Value::Array(items)) => items
                    .iter()
                    .map(serde_json::Value::as_str)
                    .collect::<Option<Vec<_>>>()
                    .map(|items| provides(id, &items)),
                Some(_) => None,
            },
            ("getVersion", "()Lnet/fabricmc/loader/api/Version;", []) => field("version")
                .and_then(|v| v.as_str())
                .and_then(|text| exact_version(id, text)),
            _ => None,
        }
    }

    /// A call on a `getCustomValues()` map (module docs): `id` is the exact mod's, `None` the
    /// built-ins' shared empty map. Only the absent keys and the size are answered.
    fn exact_custom_values_call(
        &mut self,
        r: &MethodRef,
        id: Option<&str>,
        args: &[Value],
    ) -> Result<Value, NativeError> {
        // The keys `custom` holds, or `None` where Decaf has no exact document for `id`.
        let keys: Option<Vec<String>> = match id {
            None => Some(Vec::new()),
            Some(id) => self
                .exact_mod(id)
                .and_then(|exact| match exact.document.get("custom") {
                    None => Some(Vec::new()),
                    Some(serde_json::Value::Object(custom)) => {
                        Some(custom.keys().cloned().collect())
                    }
                    Some(_) => None,
                }),
        };
        let answer = match (
            keys,
            r.owner.as_str(),
            r.name.as_str(),
            r.descriptor.as_str(),
            args,
        ) {
            (Some(keys), "java/util/Map", "size", "()I", []) => {
                i32::try_from(keys.len()).ok().map(Value::Int)
            }
            (Some(keys), "java/util/Map", "isEmpty", "()Z", []) => {
                Some(Value::Int(i32::from(keys.is_empty())))
            }
            // A `String` key (or `null`, which no `HashMap` of these holds): `HashMap` compares it
            // with `String.equals`. A key of another class would run that class's own `equals`;
            // that includes every host singleton a `Value::Ref` marker stands for (an enum
            // constant, a charset), which is not a `String` whatever its marker text.
            (
                Some(keys),
                "java/util/Map",
                name @ ("get" | "containsKey"),
                "(Ljava/lang/Object;)Ljava/lang/Object;" | "(Ljava/lang/Object;)Z",
                [key @ Value::Ref(_)],
            ) if plain_string_or_null(key) => {
                let present = match key {
                    Value::Ref(Some(key)) => keys.iter().any(|k| k == key),
                    _ => false,
                };
                match (name, present) {
                    ("get", false) if r.descriptor.ends_with("Ljava/lang/Object;") => {
                        Some(Value::Ref(None))
                    }
                    ("get", true) if r.descriptor.ends_with("Ljava/lang/Object;") => {
                        if let (Some(id), Value::Ref(Some(key))) = (id, key) {
                            self.exact_mod(id)
                                .and_then(|exact| exact.document.get("custom"))
                                .and_then(|custom| custom.get(key))
                                .map(|val| exact_custom_value(id, &push_pointer("", key), val))
                        } else {
                            None
                        }
                    }
                    ("containsKey", _) if r.descriptor.ends_with(")Z") => {
                        Some(Value::Int(i32::from(present)))
                    }
                    _ => None,
                }
            }
            _ => None,
        };
        match answer {
            Some(value) => Ok(value),
            None => self.unknown_host_call(r),
        }
    }

    /// HotSpot bridge helper: entries of a `getCustomValues()` handle in document order:
    /// `Some(None)` for a built-in's shared `Collections.emptyMap()`, `Some(Some(entries))` for an
    /// exact mod's `V1ModMetadata` (whose bridge builds `Collections.unmodifiableMap(new HashMap)`
    /// in the same insertion order as `V1ModMetadataParser`), or `None` for any other handle.
    pub fn fabric_exact_custom_values_entries(
        &self,
        handle: &HostRef,
    ) -> Option<Option<Vec<(String, Value)>>> {
        let values = strings(
            &Value::Host(handle.clone()),
            HostKind::FabricExactCustomValues,
        )?;
        match values.as_slice() {
            [] => Some(None),
            [id] => match self.exact_mod(id)?.document.get("custom") {
                None => Some(Some(Vec::new())),
                Some(serde_json::Value::Object(map)) => Some(Some(
                    map.iter()
                        .map(|(k, v)| (k.clone(), exact_custom_value(id, &push_pointer("", k), v)))
                        .collect(),
                )),
                Some(_) => None,
            },
            _ => None,
        }
    }

    /// HotSpot bridge helper: elements of a `FabricExactCustomIter` handle (`CvArray#iterator()`
    /// or `CvObject#iterator()`), in document / index order.
    pub fn fabric_exact_custom_iter_entries(
        &self,
        handle: &HostRef,
    ) -> Option<FabricExactCustomIterEntries> {
        let values = strings(
            &Value::Host(handle.clone()),
            HostKind::FabricExactCustomIter,
        )?;
        match values.as_slice() {
            [kind, id, ptr, _serial] => {
                let node = self.exact_mod(id)?.document.get("custom")?.pointer(ptr)?;
                match (kind.as_str(), node) {
                    ("arr", serde_json::Value::Array(items)) => {
                        Some(FabricExactCustomIterEntries::Array(
                            items
                                .iter()
                                .enumerate()
                                .map(|(i, v)| {
                                    exact_custom_value(id, &push_pointer(ptr, &i.to_string()), v)
                                })
                                .collect(),
                        ))
                    }
                    ("obj", serde_json::Value::Object(map)) => {
                        Some(FabricExactCustomIterEntries::Object(
                            map.iter()
                                .map(|(k, v)| {
                                    (k.clone(), exact_custom_value(id, &push_pointer(ptr, k), v))
                                })
                                .collect(),
                        ))
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// Answer a call on an exact `CustomValueImpl$*` receiver (Fabric Loader 0.20.1 bytecode).
    fn exact_custom_value_call(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        parts: &[String],
        args: &[Value],
    ) -> Result<Value, NativeError> {
        if !CUSTOM_VALUE_OWNERS.contains(&r.owner.as_str()) {
            return self.unknown_host_call(r);
        }
        let Some(tag) = parts.first().map(String::as_str) else {
            return self.unknown_host_call(r);
        };
        let cv_type = match tag {
            "obj" => "OBJECT",
            "arr" => "ARRAY",
            "str" => "STRING",
            "num" => "NUMBER",
            "bool" => "BOOLEAN",
            "null" => "NULL",
            _ => return self.unknown_host_call(r),
        };
        match (r.name.as_str(), r.descriptor.as_str(), args) {
            ("getType", "()Lnet/fabricmc/loader/api/metadata/CustomValue$CvType;", []) => {
                Ok(cv_type_enum(cv_type))
            }
            ("getAsObject", "()Lnet/fabricmc/loader/api/metadata/CustomValue$CvObject;", []) => {
                if tag == "obj" {
                    Ok(receiver.clone())
                } else {
                    Err(custom_cast_error(cv_type, "Object"))
                }
            }
            ("getAsArray", "()Lnet/fabricmc/loader/api/metadata/CustomValue$CvArray;", []) => {
                if tag == "arr" {
                    Ok(receiver.clone())
                } else {
                    Err(custom_cast_error(cv_type, "Array"))
                }
            }
            ("getAsString", "()Ljava/lang/String;", []) => {
                if tag != "str" {
                    return Err(custom_cast_error(cv_type, "String"));
                }
                let [_, id, ptr] = parts else {
                    return self.unknown_host_call(r);
                };
                match self
                    .exact_mod(id)
                    .and_then(|m| m.document.get("custom"))
                    .and_then(|c| c.pointer(ptr))
                    .and_then(serde_json::Value::as_str)
                {
                    Some(s) => Ok(text(s)),
                    None => self.unknown_host_call(r),
                }
            }
            ("getAsNumber", "()Ljava/lang/Number;", []) => {
                if tag != "num" {
                    return Err(custom_cast_error(cv_type, "Number"));
                }
                let [_, id, ptr] = parts else {
                    return self.unknown_host_call(r);
                };
                match self
                    .exact_mod(id)
                    .and_then(|m| m.document.get("custom"))
                    .and_then(|c| c.pointer(ptr))
                    .and_then(serde_json::Value::as_f64)
                    .filter(|d| d.is_finite())
                {
                    Some(d) => Ok(Value::Float(d)),
                    None => self.unknown_host_call(r),
                }
            }
            ("getAsBoolean", "()Z", []) => {
                if tag != "bool" {
                    return Err(custom_cast_error(cv_type, "Boolean"));
                }
                match parts.get(1).map(String::as_str) {
                    Some("true") => Ok(Value::Int(1)),
                    Some("false") => Ok(Value::Int(0)),
                    _ => self.unknown_host_call(r),
                }
            }
            ("size", "()I", []) if tag == "obj" || tag == "arr" => {
                let [_, id, ptr] = parts else {
                    return self.unknown_host_call(r);
                };
                let len = match (
                    tag,
                    self.exact_mod(id)
                        .and_then(|m| m.document.get("custom"))
                        .and_then(|c| c.pointer(ptr)),
                ) {
                    ("obj", Some(serde_json::Value::Object(map))) => i32::try_from(map.len()).ok(),
                    ("arr", Some(serde_json::Value::Array(items))) => {
                        i32::try_from(items.len()).ok()
                    }
                    _ => None,
                };
                match len {
                    Some(n) => Ok(Value::Int(n)),
                    None => self.unknown_host_call(r),
                }
            }
            ("containsKey", "(Ljava/lang/String;)Z", [Value::Ref(key)]) if tag == "obj" => {
                let [_, id, ptr] = parts else {
                    return self.unknown_host_call(r);
                };
                match self
                    .exact_mod(id)
                    .and_then(|m| m.document.get("custom"))
                    .and_then(|c| c.pointer(ptr))
                {
                    Some(serde_json::Value::Object(map)) => Ok(Value::Int(i32::from(
                        key.as_ref().is_some_and(|k| map.contains_key(k)),
                    ))),
                    _ => self.unknown_host_call(r),
                }
            }
            (
                "get",
                "(Ljava/lang/String;)Lnet/fabricmc/loader/api/metadata/CustomValue;",
                [Value::Ref(key)],
            ) if tag == "obj" => {
                let [_, id, ptr] = parts else {
                    return self.unknown_host_call(r);
                };
                match self
                    .exact_mod(id)
                    .and_then(|m| m.document.get("custom"))
                    .and_then(|c| c.pointer(ptr))
                {
                    Some(serde_json::Value::Object(map)) => match key {
                        None => Ok(Value::Ref(None)),
                        Some(k) => match map.get(k) {
                            None => Ok(Value::Ref(None)),
                            Some(val) => Ok(exact_custom_value(id, &push_pointer(ptr, k), val)),
                        },
                    },
                    _ => self.unknown_host_call(r),
                }
            }
            ("get", "(I)Lnet/fabricmc/loader/api/metadata/CustomValue;", [Value::Int(idx)])
                if tag == "arr" =>
            {
                let [_, id, ptr] = parts else {
                    return self.unknown_host_call(r);
                };
                let items = self
                    .exact_mod(id)
                    .and_then(|m| m.document.get("custom"))
                    .and_then(|c| c.pointer(ptr))
                    .and_then(serde_json::Value::as_array)
                    .cloned();
                let Some(items) = items else {
                    return self.unknown_host_call(r);
                };
                if *idx < 0 || (*idx as usize) >= items.len() {
                    return Err(NativeError::UncaughtException {
                        class: "java/lang/IndexOutOfBoundsException".into(),
                        message: Some(format!(
                            "Index {idx} out of bounds for length {}",
                            items.len()
                        )),
                        frame: None,
                    });
                }
                Ok(exact_custom_value(
                    id,
                    &push_pointer(ptr, &idx.to_string()),
                    &items[*idx as usize],
                ))
            }
            ("iterator", "()Ljava/util/Iterator;", []) if tag == "obj" || tag == "arr" => {
                let [_, id, ptr] = parts else {
                    return self.unknown_host_call(r);
                };
                self.fabric_exact_paths += 1;
                let serial = self.fabric_exact_paths.to_string();
                Ok(Value::Host(HostRef::of_values(
                    HostKind::FabricExactCustomIter,
                    &[text(tag), text(id), text(ptr), text(&serial)],
                )))
            }
            _ => self.unknown_host_call(r),
        }
    }

    fn exact_origin_call(
        &mut self,
        r: &MethodRef,
        (kind, first, second): (String, String, Option<String>),
    ) -> Result<Value, NativeError> {
        if !ORIGIN_OWNERS.contains(&r.owner.as_str()) {
            return self.unknown_host_call(r);
        }
        let nested = kind == "NESTED";
        let answer = match (r.name.as_str(), r.descriptor.as_str()) {
            ("getKind", "()Lnet/fabricmc/loader/api/metadata/ModOrigin$Kind;") => {
                crate::runtime::mod_origin::kind_value(&kind)
            }
            ("getParentModId", "()Ljava/lang/String;") if nested => Some(text(&first)),
            ("getParentSubLocation", "()Ljava/lang/String;") if nested => {
                second.as_deref().map(text)
            }
            _ => None,
        };
        match answer {
            Some(value) => Ok(value),
            None => self.unknown_host_call(r),
        }
    }
}

/// `getVersion()`'s object, only where it crosses as the class Fabric builds for `text`: the
/// version handle's class rule must name it exactly (`SemanticVersionImpl`, canonical per mod id).
/// wave-1220 P2: a text `SemanticVersionImpl` surely refuses is a `StringVersion`
/// (`fabric_version::mod_string_version`). Any other text the semantic allow-list leaves out
/// (`2026.01.05`, which Fabric re-spells) stays counted.
fn exact_version(id: &str, text: &str) -> Option<Value> {
    let value = crate::runtime::fabric_version::mod_version(id, text)
        .or_else(|| crate::runtime::fabric_version::mod_string_version(id, text))?;
    match &value {
        Value::Host(handle) if handle.class().is_some() => Some(value),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `crates/decaf-hotspot/tests/modmeta/cases/full.json`, copied: the
    /// oracle printed `tests/modmeta/expected.txt` for that file.
    pub(crate) const FULL: &str = r#"{"schemaVersion":1,"id":"modmeta_full","version":"1.2.3+build.4","name":"Mod Meta é Full","description":"A \"quoted\" description.\nSecond line.","environment":"*","authors":["A"],"contact":{"homepage":"https://example.invalid"},"license":"MIT","custom":{"modmenu":{"badges":["library"]},"a":1,"":null},"entrypoints":{"main":["probe.Probe"],"server":["probe.Counted"]},"jars":[{"file":"META-INF/jars/lib-0.3.0.jar"}]}"#;
    /// `crates/decaf-hotspot/tests/modmeta/cases/minimal.json`, copied: the
    /// oracle printed `tests/modmeta/expected.txt` for that file.
    pub(crate) const MINIMAL: &str = r#"{"schemaVersion":1,"id":"modmeta_min","version":"1.0.0"}"#;
    /// `crates/decaf-hotspot/tests/modmeta/cases/emptyname.json`, copied: the
    /// oracle printed `tests/modmeta/expected.txt` for that file.
    pub(crate) const EMPTY_NAME: &str = r#"{"schemaVersion":1,"id":"modmeta_empty","version":"abc","name":"","description":"","environment":"server","custom":{}}"#;
    /// `crates/decaf-hotspot/tests/modmeta/cases/client.json`, copied: the
    /// oracle printed `tests/modmeta/expected.txt` for that file.
    pub(crate) const CLIENT: &str = r#"{"schemaVersion":1,"id":"modmeta_client","version":"2.0.0-beta.1","environment":"client"}"#;
    /// `crates/decaf-hotspot/tests/modmeta/cases/nested.json`, copied: the
    /// oracle printed `tests/modmeta/expected.txt` for that file.
    pub(crate) const NESTED: &str =
        r#"{"schemaVersion":1,"id":"modmeta_lib","version":"0.3.0","name":"Lib"}"#;

    fn exact(json: &str, origin: FabricExactOrigin) -> FabricExactMod {
        let id = serde_json::from_str::<serde_json::Value>(json).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned();
        FabricExactMod::from_bytes(&id, json.as_bytes(), origin).unwrap()
    }

    fn call(owner: &str, name: &str, descriptor: &str) -> MethodRef {
        MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        }
    }

    /// The call is answered and counted once.
    fn counted_once(host: &mut StdHost, receiver: &Value, r: MethodRef, args: &[Value]) {
        let before = host.unknown_host_call_count();
        host.fabric_exact_instance(&r, receiver, args)
            .unwrap()
            .unwrap();
        assert_eq!(host.unknown_host_call_count(), before + 1, "{r:?}");
    }

    fn host() -> StdHost {
        let mut host = StdHost::default();
        host.set_exact_fabric_mods(BTreeMap::from([
            (
                "modmeta_full".to_owned(),
                exact(FULL, FabricExactOrigin::Path("/srv/mods/full.jar".into())),
            ),
            (
                "modmeta_min".to_owned(),
                exact(MINIMAL, FabricExactOrigin::Path("/srv/mods/min.jar".into())),
            ),
            (
                "modmeta_empty".to_owned(),
                exact(
                    EMPTY_NAME,
                    FabricExactOrigin::Path("/srv/mods/empty.jar".into()),
                ),
            ),
            (
                "modmeta_client".to_owned(),
                exact(
                    CLIENT,
                    FabricExactOrigin::Path("/srv/mods/client.jar".into()),
                ),
            ),
            (
                "modmeta_lib".to_owned(),
                exact(
                    NESTED,
                    FabricExactOrigin::Nested {
                        parent: "modmeta_full".into(),
                        entry: Some("META-INF/jars/lib-0.3.0.jar".into()),
                    },
                ),
            ),
        ]));
        host
    }

    fn answer(host: &mut StdHost, receiver: &Value, r: MethodRef, args: &[Value]) -> Value {
        host.fabric_exact_instance(&r, receiver, args)
            .expect("an exact receiver is always answered or counted")
            .unwrap()
    }

    fn string(value: Value) -> String {
        match value {
            Value::Ref(Some(text)) => text,
            other => panic!("{other:?}"),
        }
    }

    /// The values `tests/modmeta/Oracle.java` printed on Fabric Loader 0.20.1 (JDK 25, unshare
    /// -rn) for the same documents: `crates/decaf-hotspot/tests/modmeta/expected.txt`.
    #[test]
    fn metadata_and_origin_answer_what_the_real_loader_printed() {
        let mut host = host();
        let meta = "net/fabricmc/loader/api/metadata/ModMetadata";
        let rows = [
            (
                "modmeta_full",
                "Mod Meta \u{e9} Full",
                "A \"quoted\" description.\nSecond line.",
                "UNIVERSAL",
                [true, true, false, true],
            ),
            ("modmeta_min", "modmeta_min", "", "UNIVERSAL", [false; 4]),
            ("modmeta_empty", "modmeta_empty", "", "SERVER", [false; 4]),
            ("modmeta_client", "modmeta_client", "", "CLIENT", [false; 4]),
            ("modmeta_lib", "Lib", "", "UNIVERSAL", [false; 4]),
        ];
        for (id, name, description, environment, custom) in rows {
            let container = loader::container(id, None);
            for (owner, descriptor) in [
                (
                    CONTAINER_IMPL,
                    "()Lnet/fabricmc/loader/api/metadata/ModMetadata;",
                ),
                (
                    CONTAINER_IMPL,
                    "()Lnet/fabricmc/loader/impl/metadata/LoaderModMetadata;",
                ),
                (
                    "net/fabricmc/loader/api/ModContainer",
                    "()Lnet/fabricmc/loader/api/metadata/ModMetadata;",
                ),
            ] {
                let got = answer(
                    &mut host,
                    &container,
                    call(owner, "getMetadata", descriptor),
                    &[],
                );
                assert_eq!(got, metadata(id, false));
                assert_eq!(
                    match &got {
                        Value::Host(handle) => handle.class(),
                        _ => None,
                    },
                    Some(V1_MOD_METADATA)
                );
            }
            let m = metadata(id, false);
            for owner in [meta, V1_MOD_METADATA] {
                assert_eq!(
                    string(answer(
                        &mut host,
                        &m,
                        call(owner, "getId", "()Ljava/lang/String;"),
                        &[]
                    )),
                    id
                );
                assert_eq!(
                    string(answer(
                        &mut host,
                        &m,
                        call(owner, "getName", "()Ljava/lang/String;"),
                        &[]
                    )),
                    name
                );
                assert_eq!(
                    string(answer(
                        &mut host,
                        &m,
                        call(owner, "getDescription", "()Ljava/lang/String;"),
                        &[]
                    )),
                    description
                );
                assert_eq!(
                    string(answer(
                        &mut host,
                        &m,
                        call(owner, "getType", "()Ljava/lang/String;"),
                        &[]
                    )),
                    "fabric"
                );
                assert_eq!(
                    string(answer(
                        &mut host,
                        &m,
                        call(
                            owner,
                            "getEnvironment",
                            "()Lnet/fabricmc/loader/api/metadata/ModEnvironment;"
                        ),
                        &[]
                    )),
                    format!("enum/net/fabricmc/loader/api/metadata/ModEnvironment/{environment}")
                );
            }
            for (key, expected) in Lines::CUSTOM.iter().zip(custom) {
                let got = answer(
                    &mut host,
                    &m,
                    call(
                        "net/fabricmc/loader/impl/metadata/AbstractModMetadata",
                        "containsCustomValue",
                        "(Ljava/lang/String;)Z",
                    ),
                    &[text(key)],
                );
                assert_eq!(got, Value::Int(i32::from(expected)), "{id} {key}");
            }
            assert_eq!(host.unknown_host_call_count(), 0, "{id}");
        }
        let origin_of = |host: &mut StdHost, id: &str| {
            answer(
                host,
                &loader::container(id, None),
                call(
                    CONTAINER_IMPL,
                    "getOrigin",
                    "()Lnet/fabricmc/loader/api/metadata/ModOrigin;",
                ),
                &[],
            )
        };
        let path = origin_of(&mut host, "modmeta_full");
        let Value::Host(handle) = &path else { panic!() };
        assert_eq!(handle.class(), Some(MOD_ORIGIN_IMPL));
        assert_eq!(
            origin_text(handle, &mut crate::runtime::MarkerText)
                .unwrap()
                .as_deref(),
            Some("/srv/mods/full.jar")
        );
        let nested = origin_of(&mut host, "modmeta_lib");
        let Value::Host(nested_handle) = &nested else {
            panic!()
        };
        assert_eq!(
            origin_text(nested_handle, &mut crate::runtime::MarkerText)
                .unwrap()
                .as_deref(),
            Some("modmeta_full:META-INF/jars/lib-0.3.0.jar")
        );
        for (name, expected) in [
            ("getParentModId", "modmeta_full"),
            ("getParentSubLocation", "META-INF/jars/lib-0.3.0.jar"),
        ] {
            assert_eq!(
                string(answer(
                    &mut host,
                    &nested,
                    call(MOD_ORIGIN_IMPL, name, "()Ljava/lang/String;"),
                    &[]
                )),
                expected
            );
        }
        assert_eq!(host.unknown_host_call_count(), 0);
        assert_eq!(
            answer(
                &mut host,
                &nested,
                call(
                    MOD_ORIGIN_IMPL,
                    "getKind",
                    "()Lnet/fabricmc/loader/api/metadata/ModOrigin$Kind;"
                ),
                &[]
            ),
            crate::runtime::mod_origin::kind_value("NESTED").unwrap()
        );
    }

    /// Review round 4: a nested origin whose entry Fabric picks by a thread race answers its
    /// parent and kind, and counts `getParentSubLocation` and `toString`.
    #[test]
    fn an_uncertain_nested_entry_is_counted_and_its_parent_answered() {
        let mut host = StdHost::default();
        host.set_exact_fabric_mods(BTreeMap::from([(
            "modmeta_lib".to_owned(),
            exact(
                NESTED,
                FabricExactOrigin::Nested {
                    parent: "modmeta_full".into(),
                    entry: None,
                },
            ),
        )]));
        let origin = answer(
            &mut host,
            &loader::container("modmeta_lib", None),
            call(
                CONTAINER_IMPL,
                "getOrigin",
                "()Lnet/fabricmc/loader/api/metadata/ModOrigin;",
            ),
            &[],
        );
        let Value::Host(handle) = &origin else {
            panic!("{origin:?}")
        };
        assert_eq!(origin_text(handle, &mut crate::runtime::MarkerText).unwrap(), None);
        assert_eq!(
            string(answer(
                &mut host,
                &origin,
                call(MOD_ORIGIN_IMPL, "getParentModId", "()Ljava/lang/String;"),
                &[]
            )),
            "modmeta_full"
        );
        assert_eq!(
            answer(
                &mut host,
                &origin,
                call(
                    MOD_ORIGIN_IMPL,
                    "getKind",
                    "()Lnet/fabricmc/loader/api/metadata/ModOrigin$Kind;"
                ),
                &[]
            ),
            crate::runtime::mod_origin::kind_value("NESTED").unwrap()
        );
        assert_eq!(host.unknown_host_call_count(), 0);
        let _ = answer(
            &mut host,
            &origin,
            call(
                MOD_ORIGIN_IMPL,
                "getParentSubLocation",
                "()Ljava/lang/String;",
            ),
            &[],
        );
        assert_eq!(host.unknown_host_call_count(), 1);
    }

    /// Everything off the allow-list is counted: path members, the throwing accessors, the
    /// loader objects this module does not build, a built-in mod.
    #[test]
    fn off_the_allow_list_is_counted() {
        let mut host = host();
        let m = metadata("modmeta_full", false);
        let mut counted = 0;
        let mut expect_counted =
            |host: &mut StdHost, receiver: &Value, r: MethodRef, args: &[Value]| {
                host.fabric_exact_instance(&r, receiver, args)
                    .unwrap()
                    .unwrap();
                counted += 1;
                assert_eq!(host.unknown_host_call_count(), counted, "{r:?}");
            };
        for (name, descriptor) in [
            ("getAuthors", "()Ljava/util/Collection;"),
            ("getContributors", "()Ljava/util/Collection;"),
            (
                "getContact",
                "()Lnet/fabricmc/loader/api/metadata/ContactInformation;",
            ),
            ("getLicense", "()Ljava/util/Collection;"),
            ("getDependencies", "()Ljava/util/Collection;"),
            ("getIconPath", "(I)Ljava/util/Optional;"),
        ] {
            let args: &[Value] = match descriptor {
                "(I)Ljava/util/Optional;" => &[Value::Int(16)],
                _ => &[],
            };
            expect_counted(&mut host, &m, call(V1_MOD_METADATA, name, descriptor), args);
        }
        let path = origin(
            "modmeta_full",
            &FabricExactOrigin::Path("/srv/mods/full.jar".into()),
        );
        for name in ["getPaths", "getParentModId", "getParentSubLocation"] {
            let descriptor = if name == "getPaths" {
                "()Ljava/util/List;"
            } else {
                "()Ljava/lang/String;"
            };
            expect_counted(
                &mut host,
                &path,
                call(MOD_ORIGIN_IMPL, name, descriptor),
                &[],
            );
        }
        let container = loader::container("modmeta_full", None);
        for (name, descriptor) in [
            ("getRootPaths", "()Ljava/util/List;"),
            ("getRootPath", "()Ljava/nio/file/Path;"),
            ("getPath", "(Ljava/lang/String;)Ljava/nio/file/Path;"),
            ("findPath", "(Ljava/lang/String;)Ljava/util/Optional;"),
        ] {
            let args: &[Value] = if descriptor.starts_with("(Ljava") {
                &[Value::Ref(Some("x".into()))]
            } else {
                &[]
            };
            expect_counted(
                &mut host,
                &container,
                call(CONTAINER_IMPL, name, descriptor),
                args,
            );
        }
        // A container that is not exact: its metadata object has a certain class and id, and
        // nothing else (`StringUtils.getModVersion` in Servux loops `getAllMods()` calling
        // `getMetadata().getId()`, so the built-ins must answer that much).
        for (id, class) in [
            ("minecraft", BUILTIN_METADATA_WRAPPER),
            ("java", BUILTIN_METADATA_WRAPPER),
            ("fabricloader", V1_MOD_METADATA),
            ("fabric-api-base", V1_MOD_METADATA),
        ] {
            let container = loader::container(id, None);
            let before = host.unknown_host_call_count();
            let m = host
                .fabric_exact_instance(
                    &call(
                        "net/fabricmc/loader/api/ModContainer",
                        "getMetadata",
                        "()Lnet/fabricmc/loader/api/metadata/ModMetadata;",
                    ),
                    &container,
                    &[],
                )
                .unwrap()
                .unwrap();
            let Value::Host(handle) = &m else { panic!() };
            assert_eq!(handle.class(), Some(class), "{id}");
            assert_eq!(
                host.fabric_exact_instance(&call(class, "getId", "()Ljava/lang/String;"), &m, &[])
                    .unwrap()
                    .unwrap(),
                text(id)
            );
            assert_eq!(host.unknown_host_call_count(), before, "{id}");
            for (name, descriptor) in [
                ("getName", "()Ljava/lang/String;"),
                ("getType", "()Ljava/lang/String;"),
                ("getVersion", "()Lnet/fabricmc/loader/api/Version;"),
                (
                    "getEnvironment",
                    "()Lnet/fabricmc/loader/api/metadata/ModEnvironment;",
                ),
            ] {
                expect_counted(&mut host, &m, call(class, name, descriptor), &[]);
            }
            expect_counted(
                &mut host,
                &container,
                call(
                    CONTAINER_IMPL,
                    "getOrigin",
                    "()Lnet/fabricmc/loader/api/metadata/ModOrigin;",
                ),
                &[],
            );
        }
        // No document says what class its metadata has: counted.
        expect_counted(
            &mut host,
            &loader::container("decaf_no_document", None),
            call(
                CONTAINER_IMPL,
                "getMetadata",
                "()Lnet/fabricmc/loader/api/metadata/ModMetadata;",
            ),
            &[],
        );
    }

    /// A schema-1 document whose `version` is missing, not a string, or empty never becomes a
    /// `V1ModMetadata` in Fabric Loader 0.20.1 (`VersionParser.parse` throws "Version must be a
    /// non-empty string!"), so even the id-only metadata object is not handed out: counted.
    #[test]
    fn a_document_fabric_cannot_parse_has_no_id_only_metadata() {
        let mut host = host();
        for (id, version) in [
            ("decaf_empty_version", Some(serde_json::json!(""))),
            ("decaf_number_version", Some(serde_json::json!(1))),
            ("decaf_no_version", None),
        ] {
            let mut document = serde_json::json!({"schemaVersion": 1, "id": id});
            if let Some(version) = version {
                document["version"] = version;
            }
            host.fabric_metadata.insert(id.to_owned(), document);
            let before = host.unknown_host_call_count();
            host.fabric_exact_instance(
                &call(
                    CONTAINER_IMPL,
                    "getMetadata",
                    "()Lnet/fabricmc/loader/api/metadata/ModMetadata;",
                ),
                &loader::container(id, None),
                &[],
            )
            .unwrap()
            .unwrap();
            assert_eq!(host.unknown_host_call_count(), before + 1, "{id}");
        }
    }

    /// The rows for mod threads hold what the calls answer, and nothing where a call counts.
    #[test]
    fn mod_rows_are_what_the_calls_answer() {
        assert_eq!(StdHost::default().exact_mod_rows(), vec![]);
        let mut host = host();
        // A mod is loaded when the launch has its metadata, exact or not.
        for json in [FULL, MINIMAL, EMPTY_NAME, CLIENT, NESTED] {
            let document: serde_json::Value = serde_json::from_str(json).unwrap();
            let id = document["id"].as_str().unwrap().to_owned();
            host.fabric_metadata.insert(id, document);
        }
        host.fabric_metadata.insert(
            "decaf_no_version".to_owned(),
            serde_json::json!({"schemaVersion": 1, "id": "decaf_no_version"}),
        );
        let rows = host.exact_mod_rows();
        let (mut exact, mut unknown) = (0, 0);
        for row in &rows {
            let before = host.unknown_host_call_count();
            let mut ask = |owner: &str, name: &str, descriptor: &str, receiver: &Value| {
                let answer =
                    host.fabric_exact_instance(&call(owner, name, descriptor), receiver, &[]);
                let counted = host.unknown_host_call_count() != before;
                (!counted).then(|| answer.unwrap().unwrap())
            };
            let metadata = ask(
                CONTAINER_IMPL,
                "getMetadata",
                "()Lnet/fabricmc/loader/api/metadata/ModMetadata;",
                &row.container,
            );
            assert_eq!(row.metadata, metadata);
            let version = metadata.and_then(|metadata| {
                ask(
                    V1_MOD_METADATA,
                    "getVersion",
                    "()Lnet/fabricmc/loader/api/Version;",
                    &metadata,
                )
            });
            assert_eq!(
                row.version.as_ref().map(|(value, _)| value),
                version.as_ref()
            );
            match &row.version {
                Some(_) => exact += 1,
                None => unknown += 1,
            }
            let id = loader::container_id(&row.container).unwrap();
            let at = host.exact_container_row(&rows, &id).unwrap();
            assert_eq!(rows[at].container, row.container);
        }
        assert!(exact > 0 && unknown > 0, "{exact} {unknown}");
        assert!(rows.iter().any(|row| {
            row.version
                .as_ref()
                .is_some_and(|(_, text)| text == "1.2.3+build.4")
        }));
        assert_eq!(host.exact_container_row(&rows, "decaf_absent"), None);
    }

    /// `fabricloader` answers from the 0.20.1 jar's own document; its origin is counted.
    #[test]
    fn the_loader_mod_is_exact_but_its_origin_is_counted() {
        let mut host = StdHost::default();
        host.set_exact_fabric_mods(BTreeMap::from([(
            "fabricloader".to_owned(),
            FabricExactMod::fabric_loader(),
        )]));
        let container = loader::container("fabricloader", None);
        let m = host
            .fabric_exact_instance(
                &call(
                    CONTAINER_IMPL,
                    "getMetadata",
                    "()Lnet/fabricmc/loader/api/metadata/ModMetadata;",
                ),
                &container,
                &[],
            )
            .unwrap()
            .unwrap();
        for (name, expected) in [
            ("getId", "fabricloader"),
            ("getName", "Fabric Loader"),
            ("getDescription", "The base mod loader."),
            ("getType", "fabric"),
        ] {
            assert_eq!(
                host.fabric_exact_instance(
                    &call(V1_MOD_METADATA, name, "()Ljava/lang/String;"),
                    &m,
                    &[]
                )
                .unwrap()
                .unwrap(),
                text(expected)
            );
        }
        assert_eq!(
            host.exact_container_version("fabricloader"),
            Some(Some("0.20.1".into()))
        );
        assert_eq!(host.unknown_host_call_count(), 0);
        host.fabric_exact_instance(
            &call(
                CONTAINER_IMPL,
                "getOrigin",
                "()Lnet/fabricmc/loader/api/metadata/ModOrigin;",
            ),
            &container,
            &[],
        )
        .unwrap()
        .unwrap();
        assert_eq!(host.unknown_host_call_count(), 1);
    }

    /// realpack-r5: `getCustomValue` of a key the document's `custom` lacks is `null`, a present
    /// one is counted; `getCustomValues()` is one map per metadata (and one shared
    /// `Collections.emptyMap()` for every built-in), whose `size`, `isEmpty`, and absent-key
    /// `get`/`containsKey` are answered, and everything else counted.
    #[test]
    fn custom_values_answer_absent_keys_and_count_present_ones() {
        const CV: &str = "(Ljava/lang/String;)Lnet/fabricmc/loader/api/metadata/CustomValue;";
        let mut host = StdHost::default();
        host.set_exact_fabric_mods(BTreeMap::from([(
            "mixinextras".to_owned(),
            FabricExactMod::mixinextras(),
        )]));
        let m = metadata("mixinextras", false);
        let get = |host: &mut StdHost, receiver: &Value, r: MethodRef, args: &[Value]| {
            let before = host.unknown_host_call_count();
            let value = host
                .fabric_exact_instance(&r, receiver, args)
                .unwrap()
                .unwrap();
            assert_eq!(host.unknown_host_call_count(), before, "{r:?}");
            value
        };
        let key = |k: &str| Value::Ref(Some(k.to_owned()));
        for missing in ["missing", "", "Modmenu"] {
            assert_eq!(
                get(
                    &mut host,
                    &m,
                    call(V1_MOD_METADATA, "getCustomValue", CV),
                    &[key(missing)]
                ),
                Value::Ref(None)
            );
        }
        assert_eq!(
            get(
                &mut host,
                &m,
                call(
                    V1_MOD_METADATA,
                    "containsCustomValue",
                    "(Ljava/lang/String;)Z"
                ),
                &[key("modmenu")]
            ),
            Value::Int(1)
        );
        // realpack-r6 NB6: a `null` key is the `HashMap`'s: absent, so `false` and `null`.
        for name in ["containsCustomValue", "containsCustomElement"] {
            assert_eq!(
                get(
                    &mut host,
                    &m,
                    call(V1_MOD_METADATA, name, "(Ljava/lang/String;)Z"),
                    &[Value::Ref(None)]
                ),
                Value::Int(0)
            );
        }
        assert_eq!(
            get(
                &mut host,
                &m,
                call(V1_MOD_METADATA, "getCustomValue", CV),
                &[Value::Ref(None)]
            ),
            Value::Ref(None)
        );
        let modmenu = get(
            &mut host,
            &m,
            call(V1_MOD_METADATA, "getCustomValue", CV),
            &[key("modmenu")],
        );
        assert_eq!(
            match &modmenu {
                Value::Host(h) => h.class(),
                _ => None,
            },
            Some(CUSTOM_VALUE_OBJECT)
        );
        let values = get(
            &mut host,
            &m,
            call(V1_MOD_METADATA, "getCustomValues", "()Ljava/util/Map;"),
            &[],
        );
        let again = get(
            &mut host,
            &m,
            call(V1_MOD_METADATA, "getCustomValues", "()Ljava/util/Map;"),
            &[],
        );
        let (Value::Host(a), Value::Host(b)) = (&values, &again) else {
            panic!("{values:?}")
        };
        assert_eq!(a.same_object(b), Some(true));
        let map = |name: &str, descriptor: &str| call("java/util/Map", name, descriptor);
        assert_eq!(
            get(&mut host, &values, map("size", "()I"), &[]),
            Value::Int(1)
        );
        assert_eq!(
            get(&mut host, &values, map("isEmpty", "()Z"), &[]),
            Value::Int(0)
        );
        assert_eq!(
            get(
                &mut host,
                &values,
                map("containsKey", "(Ljava/lang/Object;)Z"),
                &[key("modmenu")]
            ),
            Value::Int(1)
        );
        assert_eq!(
            get(
                &mut host,
                &values,
                map("containsKey", "(Ljava/lang/Object;)Z"),
                &[Value::Ref(None)]
            ),
            Value::Int(0)
        );
        assert_eq!(
            get(
                &mut host,
                &values,
                map("get", "(Ljava/lang/Object;)Ljava/lang/Object;"),
                &[key("missing")]
            ),
            Value::Ref(None)
        );
        assert_eq!(
            get(
                &mut host,
                &values,
                map("get", "(Ljava/lang/Object;)Ljava/lang/Object;"),
                &[key("modmenu")]
            ),
            modmenu
        );
        counted_once(
            &mut host,
            &values,
            map("entrySet", "()Ljava/util/Set;"),
            &[],
        );
        counted_once(&mut host, &values, map("keySet", "()Ljava/util/Set;"), &[]);

        // The built-ins: `BuiltinModMetadata` constants, one shared empty map.
        let java = metadata("java", true);
        let minecraft = metadata("minecraft", true);
        assert_eq!(
            get(
                &mut host,
                &java,
                call(BUILTIN_METADATA_WRAPPER, "getCustomValue", CV),
                &[key("x")]
            ),
            Value::Ref(None)
        );
        assert_eq!(
            get(
                &mut host,
                &java,
                call(
                    BUILTIN_METADATA_WRAPPER,
                    "containsCustomValue",
                    "(Ljava/lang/String;)Z"
                ),
                &[key("x")]
            ),
            Value::Int(0)
        );
        let empty = |host: &mut StdHost, m: &Value| {
            get(
                host,
                m,
                call(
                    BUILTIN_METADATA_WRAPPER,
                    "getCustomValues",
                    "()Ljava/util/Map;",
                ),
                &[],
            )
        };
        let (Value::Host(java_map), Value::Host(minecraft_map)) =
            (empty(&mut host, &java), empty(&mut host, &minecraft))
        else {
            panic!()
        };
        assert_eq!(java_map.same_object(&minecraft_map), Some(true));
        assert_eq!(a.same_object(&java_map), Some(false));
        let java_map = Value::Host(java_map);
        assert_eq!(
            get(&mut host, &java_map, map("size", "()I"), &[]),
            Value::Int(0)
        );
        assert_eq!(
            get(&mut host, &java_map, map("isEmpty", "()Z"), &[]),
            Value::Int(1)
        );
        // A metadata that is neither exact nor a built-in answers only `getId`.
        counted_once(
            &mut host,
            &metadata("fabric-api-base", false),
            call(V1_MOD_METADATA, "getCustomValues", "()Ljava/util/Map;"),
            &[],
        );
    }

    /// realpack-r6: `getProvides()` is the document's `provides` strings in order, one handle per
    /// metadata (a mod without the key has an empty one of its own); the built-ins share
    /// `Collections.emptyList()`; a non-string entry (which 0.20.1's parser rejects) is counted.
    /// realpack-r7: a jar mod's container answers its root members with a root handle the
    /// bridge opens over the jar Fabric opens; a mod without a jar, a built-in, a container that
    /// is not exact, `getCodeSourcePaths` and a `null` name stay counted.
    /// `modmeta_full`'s jar: the host file Decaf reads, and where the game shows it.
    fn full_jar() -> FabricExactJar {
        FabricExactJar {
            file: "/srv/decaf/full.jar".into(),
            shown: "/horizon/game/mods/full.jar".into(),
            kind: FabricJarKind::Placed,
        }
    }

    #[test]
    fn root_members_of_a_jar_mod_are_root_handles() {
        let mut host = StdHost::default();
        host.set_exact_fabric_mods(BTreeMap::from([
            (
                "modmeta_full".to_owned(),
                exact(FULL, FabricExactOrigin::Path("/srv/mods/full.jar".into()))
                    .with_jar(full_jar()),
            ),
            (
                "modmeta_min".to_owned(),
                exact(MINIMAL, FabricExactOrigin::Path("/srv/mods/min.jar".into())),
            ),
            ("fabricloader".to_owned(), FabricExactMod::fabric_loader()),
        ]));
        let answer = |host: &mut StdHost,
                      id: &str,
                      owner: &str,
                      name: &str,
                      desc: &str,
                      args: &[Value]| {
            let before = host.unknown_host_call_count();
            let value = host
                .fabric_exact_instance(&call(owner, name, desc), &loader::container(id, None), args)
                .unwrap()
                .unwrap();
            let counted = host.unknown_host_call_count() - before;
            match value {
                Value::Host(handle) if counted == 0 => Some(fabric_exact_root(&handle).unwrap()),
                _ => {
                    assert_eq!(counted, 1, "{id} {name}");
                    None
                }
            }
        };
        let full = |member: &str, name: Option<&str>| FabricExactRoot {
            member: member.into(),
            id: "modmeta_full".into(),
            jar: full_jar(),
            name: name.map(str::to_owned),
        };
        let name = [Value::Ref(Some("assets/x.json".into()))];
        for owner in CONTAINER_OWNERS {
            assert_eq!(
                answer(
                    &mut host,
                    "modmeta_full",
                    owner,
                    "getRootPaths",
                    "()Ljava/util/List;",
                    &[]
                ),
                Some(full("getRootPaths", None))
            );
            assert_eq!(
                answer(
                    &mut host,
                    "modmeta_full",
                    owner,
                    "getRootPath",
                    "()Ljava/nio/file/Path;",
                    &[]
                ),
                Some(full("getRootPath", None))
            );
            assert_eq!(
                answer(
                    &mut host,
                    "modmeta_full",
                    owner,
                    "findPath",
                    "(Ljava/lang/String;)Ljava/util/Optional;",
                    &name
                ),
                Some(full("findPath", Some("assets/x.json")))
            );
            assert_eq!(
                answer(
                    &mut host,
                    "modmeta_full",
                    owner,
                    "getPath",
                    "(Ljava/lang/String;)Ljava/nio/file/Path;",
                    &name
                ),
                Some(full("getPath", Some("assets/x.json")))
            );
        }
        // Each lookup is its own handle; the list is one per container.
        let handle = |host: &mut StdHost, name: &str, desc: &str, args: &[Value]| {
            host.fabric_exact_instance(
                &call(CONTAINER_IMPL, name, desc),
                &loader::container("modmeta_full", None),
                args,
            )
            .unwrap()
            .unwrap()
        };
        let a = handle(
            &mut host,
            "findPath",
            "(Ljava/lang/String;)Ljava/util/Optional;",
            &name,
        );
        let b = handle(
            &mut host,
            "findPath",
            "(Ljava/lang/String;)Ljava/util/Optional;",
            &name,
        );
        assert_ne!(a, b);
        assert_eq!(
            handle(&mut host, "getRootPaths", "()Ljava/util/List;", &[]),
            handle(&mut host, "getRootPaths", "()Ljava/util/List;", &[])
        );
        // Counted: a null name, a name the zip file system rejects, the code source paths, a
        // mod without a jar, the loader's own.
        for bad in [None, Some("a\0b"), Some("a\u{FFFD}b")] {
            let bad = [Value::Ref(bad.map(str::to_owned))];
            assert_eq!(
                answer(
                    &mut host,
                    "modmeta_full",
                    CONTAINER_IMPL,
                    "findPath",
                    "(Ljava/lang/String;)Ljava/util/Optional;",
                    &bad
                ),
                None
            );
            assert_eq!(
                answer(
                    &mut host,
                    "modmeta_full",
                    CONTAINER_IMPL,
                    "getPath",
                    "(Ljava/lang/String;)Ljava/nio/file/Path;",
                    &bad
                ),
                None
            );
        }
        assert_eq!(
            answer(
                &mut host,
                "modmeta_full",
                CONTAINER_IMPL,
                "getCodeSourcePaths",
                "()Ljava/util/List;",
                &[]
            ),
            None
        );
        for id in ["modmeta_min", "fabricloader", "minecraft", "java"] {
            assert_eq!(
                answer(
                    &mut host,
                    id,
                    CONTAINER_IMPL,
                    "getRootPaths",
                    "()Ljava/util/List;",
                    &[]
                ),
                None,
                "{id}"
            );
            assert_eq!(
                answer(
                    &mut host,
                    id,
                    CONTAINER_IMPL,
                    "findPath",
                    "(Ljava/lang/String;)Ljava/util/Optional;",
                    &name
                ),
                None,
                "{id}"
            );
        }
        // The declared types the bridge checks the JDK objects against.
        for (member, declared) in [
            ("getRootPaths", "java/util/List"),
            ("getRootPath", "java/nio/file/Path"),
            ("findPath", "java/util/Optional"),
            ("getPath", "java/nio/file/Path"),
        ] {
            let value = root(member, "findPath", &full_jar(), Some(("findPath", 1)));
            let Value::Host(handle) = value else {
                unreachable!()
            };
            assert_eq!(root_types(handle.key()), &[declared], "{member}");
            // Only `findPath`'s handle is already the `Optional` (the dispatch must not wrap it).
            assert_eq!(
                is_root_optional(&Value::Host(handle)),
                member == "findPath",
                "{member}"
            );
        }
    }

    /// wave-1220 P2: the built-in containers' roots (`decaf-hotspot`'s `builtin_roots.rs`). The
    /// loader's jar goes on its exact mod (`Unplaced`), `minecraft` and `java` come from
    /// `set_fabric_builtin_roots`. Each handle carries its kind and reads back as it was written;
    /// `java` answers only `findPath` of a relative name with no `.` or `..` segment.
    #[test]
    fn builtin_roots_answer_with_their_kind() {
        let loader_jar = FabricExactJar {
            file: "/srv/decaf/builtin-fabric-loader-0.20.1.jar".into(),
            shown: "/horizon/unplaced/fabric-loader-0.20.1.jar".into(),
            kind: FabricJarKind::Unplaced,
        };
        let game_jar = FabricExactJar {
            file: "/srv/decaf/builtin-minecraft-26.3-names.zip".into(),
            shown: "/horizon/unplaced/server-26.3.jar".into(),
            kind: FabricJarKind::NamesOnly,
        };
        let java_home = FabricExactJar {
            file: String::new(),
            shown: String::new(),
            kind: FabricJarKind::JavaHome,
        };
        let mut host = StdHost::default();
        host.set_exact_fabric_mods(BTreeMap::from([(
            "fabricloader".to_owned(),
            FabricExactMod::fabric_loader().with_jar(loader_jar.clone()),
        )]));
        host.set_fabric_builtin_roots(BTreeMap::from([
            ("minecraft".to_owned(), game_jar.clone()),
            ("java".to_owned(), java_home.clone()),
        ]));
        let answer = |host: &mut StdHost, id: &str, name: &str, desc: &str, args: &[Value]| {
            let before = host.unknown_host_call_count();
            let value = host
                .fabric_exact_instance(
                    &call(CONTAINER_IMPL, name, desc),
                    &loader::container(id, None),
                    args,
                )
                .unwrap()
                .unwrap();
            let counted = host.unknown_host_call_count() - before;
            match value {
                Value::Host(handle) if counted == 0 => Some(fabric_exact_root(&handle).unwrap()),
                _ => {
                    assert_eq!(counted, 1, "{id} {name}");
                    None
                }
            }
        };
        let expect = |member: &str, id: &str, jar: &FabricExactJar, name: Option<&str>| {
            Some(FabricExactRoot {
                member: member.into(),
                id: id.into(),
                jar: jar.clone(),
                name: name.map(str::to_owned),
            })
        };
        const FIND: &str = "(Ljava/lang/String;)Ljava/util/Optional;";
        const GET: &str = "(Ljava/lang/String;)Ljava/nio/file/Path;";
        let arg = |name: &str| [Value::Ref(Some(name.to_owned()))];
        for (id, jar) in [("fabricloader", &loader_jar), ("minecraft", &game_jar)] {
            assert_eq!(
                answer(&mut host, id, "getRootPaths", "()Ljava/util/List;", &[]),
                expect("getRootPaths", id, jar, None)
            );
            assert_eq!(
                answer(&mut host, id, "getRootPath", "()Ljava/nio/file/Path;", &[]),
                expect("getRootPath", id, jar, None)
            );
            // A zip root takes `..` and `//` as zipfs does (the bridge's JDK answers them).
            for name in ["version.json", "../x", "a//b", "data/minecraft/"] {
                assert_eq!(
                    answer(&mut host, id, "findPath", FIND, &arg(name)),
                    expect("findPath", id, jar, Some(name))
                );
                assert_eq!(
                    answer(&mut host, id, "getPath", GET, &arg(name)),
                    expect("getPath", id, jar, Some(name))
                );
            }
            assert_eq!(
                answer(&mut host, id, "findPath", FIND, &[Value::Ref(None)]),
                None
            );
        }
        for name in [
            "release",
            "lib/modules",
            "data/x/moogs_structures/replace_vanilla.json",
        ] {
            assert_eq!(
                answer(&mut host, "java", "findPath", FIND, &arg(name)),
                expect("findPath", "java", &java_home, Some(name)),
                "{name}"
            );
        }
        // Counted: a name that leaves the JDK install or that the JDK cannot encode, a null
        // name, and every other root member of `java`.
        for name in [
            "",
            "/etc/passwd",
            "../x",
            "a/../b",
            "./a",
            "a/.",
            "a\0b",
            "a\u{FFFD}b",
        ] {
            assert_eq!(
                answer(&mut host, "java", "findPath", FIND, &arg(name)),
                None,
                "{name:?}"
            );
        }
        assert_eq!(
            answer(&mut host, "java", "findPath", FIND, &[Value::Ref(None)]),
            None
        );
        assert_eq!(
            answer(&mut host, "java", "getPath", GET, &arg("release")),
            None
        );
        assert_eq!(
            answer(&mut host, "java", "getRootPaths", "()Ljava/util/List;", &[]),
            None
        );
        assert_eq!(
            answer(
                &mut host,
                "java",
                "getRootPath",
                "()Ljava/nio/file/Path;",
                &[]
            ),
            None
        );
        // Integration 1220a: once `minecraft`'s names root is withdrawn (a launch not proven to
        // run the indexed game jar), every root member on it is counted, and `java` keeps its own.
        assert_eq!(
            host.withdraw_fabric_builtin_root("minecraft"),
            Some(game_jar.clone())
        );
        assert_eq!(host.withdraw_fabric_builtin_root("minecraft"), None);
        assert_eq!(
            answer(
                &mut host,
                "minecraft",
                "getRootPaths",
                "()Ljava/util/List;",
                &[]
            ),
            None
        );
        assert_eq!(
            answer(
                &mut host,
                "minecraft",
                "getRootPath",
                "()Ljava/nio/file/Path;",
                &[]
            ),
            None
        );
        for name in ["version.json", "data/minecraft/"] {
            assert_eq!(
                answer(&mut host, "minecraft", "findPath", FIND, &arg(name)),
                None
            );
            assert_eq!(
                answer(&mut host, "minecraft", "getPath", GET, &arg(name)),
                None
            );
        }
        assert_eq!(
            answer(&mut host, "java", "findPath", FIND, &arg("release")),
            expect("findPath", "java", &java_home, Some("release"))
        );
        // A `Placed` handle never names its kind, so a jar mod's handle is as before; a handle
        // that writes `placed`, or a kind it does not know, is no root handle.
        for kind in ["placed", "zipped"] {
            let handle = HostRef::of_values(
                HostKind::FabricExactRoot,
                &[
                    "getRootPaths",
                    "m",
                    "/f.jar",
                    "/horizon/game/mods/f.jar",
                    kind,
                ]
                .map(text),
            );
            assert_eq!(fabric_exact_root(&handle), None, "{kind}");
        }
        for kind in [
            FabricJarKind::Placed,
            FabricJarKind::Unplaced,
            FabricJarKind::NamesOnly,
            FabricJarKind::JavaHome,
        ] {
            assert_eq!(FabricJarKind::parse(kind.as_str()), Some(kind));
        }
    }

    #[test]
    fn get_provides_is_the_documents_strings() {
        const PROVIDES: &str = "()Ljava/util/Collection;";
        let mut host = StdHost::default();
        host.set_exact_fabric_mods(BTreeMap::from([
            ("mixinextras".to_owned(), FabricExactMod::mixinextras()),
            (
                "modmeta_min".to_owned(),
                exact(MINIMAL, FabricExactOrigin::Path("/srv/mods/min.jar".into())),
            ),
            (
                "modmeta_full".to_owned(),
                exact(FULL, FabricExactOrigin::Path("/srv/mods/full.jar".into())),
            ),
            (
                "modmeta_twice".to_owned(),
                exact(
                    r#"{"schemaVersion":1,"id":"modmeta_twice","version":"1","provides":["b","a","b"]}"#,
                    FabricExactOrigin::Path("/srv/mods/twice.jar".into()),
                ),
            ),
            (
                "modmeta_bad".to_owned(),
                exact(
                    r#"{"schemaVersion":1,"id":"modmeta_bad","version":"1","provides":["a",1]}"#,
                    FabricExactOrigin::Path("/srv/mods/bad.jar".into()),
                ),
            ),
        ]));
        let provides = |host: &mut StdHost, id: &str, builtin: bool| {
            let owner = if builtin {
                BUILTIN_METADATA_WRAPPER
            } else {
                V1_MOD_METADATA
            };
            let before = host.unknown_host_call_count();
            let value = host
                .fabric_exact_instance(
                    &call(owner, "getProvides", PROVIDES),
                    &metadata(id, builtin),
                    &[],
                )
                .unwrap()
                .unwrap();
            assert_eq!(host.unknown_host_call_count(), before, "{id}");
            let Value::Host(handle) = value else {
                panic!("{id}: {value:?}")
            };
            handle
        };
        let listed = |items: &[&str]| {
            Some(Some(
                items.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>(),
            ))
        };
        let mixinextras = provides(&mut host, "mixinextras", false);
        assert_eq!(
            fabric_exact_provides(&mixinextras),
            listed(&["com_github_llamalad7_mixinextras"])
        );
        assert_eq!(
            mixinextras.same_object(&provides(&mut host, "mixinextras", false)),
            Some(true)
        );
        let twice = provides(&mut host, "modmeta_twice", false);
        assert_eq!(fabric_exact_provides(&twice), listed(&["b", "a", "b"]));
        let full = provides(&mut host, "modmeta_full", false);
        assert_eq!(fabric_exact_provides(&full), listed(&[]));
        let min = provides(&mut host, "modmeta_min", false);
        assert_eq!(fabric_exact_provides(&min), listed(&[]));
        assert_eq!(full.same_object(&min), Some(false));
        let java = provides(&mut host, "java", true);
        assert_eq!(fabric_exact_provides(&java), Some(None));
        assert_eq!(
            java.same_object(&provides(&mut host, "minecraft", true)),
            Some(true)
        );
        assert_eq!(java.same_object(&full), Some(false));
        counted_once(
            &mut host,
            &metadata("modmeta_bad", false),
            call(V1_MOD_METADATA, "getProvides", PROVIDES),
            &[],
        );
    }

    /// realpack-r5b: the custom-values map answers `get`/`containsKey` only for a `String` (or
    /// `null`) key. A host singleton crosses as a `Value::Ref` marker too, and a document can have
    /// a `custom` key spelled exactly like one; `HashMap.containsKey(EnvType.SERVER)` is still
    /// `false` in 0.20.1, so such a key is counted, never matched as text.
    #[test]
    fn a_marker_key_is_not_a_string_key() {
        const ENUM: &str = "enum/net/fabricmc/api/EnvType/SERVER";
        let mut host = StdHost::default();
        host.set_exact_fabric_mods(BTreeMap::from([(
            "marker".to_owned(),
            exact(
                &format!(
                    r#"{{"schemaVersion":1,"id":"marker","version":"1","custom":{{"{ENUM}":1,"charset/UTF-8":2}}}}"#
                ),
                FabricExactOrigin::Path("/srv/mods/marker.jar".into()),
            ),
        )]));
        let values = host
            .fabric_exact_instance(
                &call(V1_MOD_METADATA, "getCustomValues", "()Ljava/util/Map;"),
                &metadata("marker", false),
                &[],
            )
            .unwrap()
            .unwrap();
        for marker in [ENUM, "charset/UTF-8"] {
            let key = Value::Ref(Some(marker.to_owned()));
            counted_once(
                &mut host,
                &values,
                call("java/util/Map", "containsKey", "(Ljava/lang/Object;)Z"),
                std::slice::from_ref(&key),
            );
            counted_once(
                &mut host,
                &values,
                call(
                    "java/util/Map",
                    "get",
                    "(Ljava/lang/Object;)Ljava/lang/Object;",
                ),
                &[key],
            );
        }
        // A plain `String` key is still answered.
        assert_eq!(
            host.fabric_exact_instance(
                &call("java/util/Map", "containsKey", "(Ljava/lang/Object;)Z"),
                &values,
                &[Value::Ref(Some("missing".to_owned()))],
            )
            .unwrap()
            .unwrap(),
            Value::Int(0)
        );
    }

    /// The loader's nested MixinExtras 0.5.5 answers from its own document.
    #[test]
    fn the_loaders_mixinextras_is_exact() {
        let exact = FabricExactMod::mixinextras();
        assert_eq!(exact.document["id"], "mixinextras");
        assert_eq!(exact.document["version"], "0.5.5");
        assert_eq!(
            exact.document["provides"][0],
            "com_github_llamalad7_mixinextras"
        );
        assert!(exact.origin.is_none());
    }

    /// A document Fabric reads as something else is never handed over. The bytes go through
    /// `fabric_json`, Decaf's one reader (round-3b, modmeta follow-up (b)): what it refuses is
    /// never exact, and a leniency it models (a raw control character, a BOM before a document
    /// read once, `\'`) reads as the value Fabric's own reader builds.
    #[test]
    fn only_schema_one_documents_fabric_json_reads_with_this_id_are_exact() {
        let origin = FabricExactOrigin::Path("/x.jar".into());
        let ok = br#"{"schemaVersion":1,"id":"a","version":"1.0.0"}"#;
        assert!(FabricExactMod::from_bytes("a", ok, origin.clone()).is_some());
        for bytes in [
            &br#"{"id":"a","version":"1.0.0"}"#[..],
            br#"{"schemaVersion":0,"id":"a","version":"1.0.0"}"#,
            br#"{"schemaVersion":1,"id":"b","version":"1.0.0"}"#,
            br#"{"schemaVersion":1,"id":"a","version":1}"#,
            // Fabric throws on an empty version and does not load the mod.
            br#"{"schemaVersion":1,"id":"a","version":""}"#,
            // No version: no `V1ModMetadata` exists for it either.
            br#"{"schemaVersion":1,"id":"a"}"#,
            // A BOM before a document Fabric reads twice: its reader fails on the rewind.
            b"\xef\xbb\xbf{\"id\":\"a\",\"schemaVersion\":1,\"version\":\"1.0.0\"}",
            // A duplicated root key: Fabric merges a second `custom`, serde keeps the last.
            br#"{"schemaVersion":1,"id":"a","version":"1.0.0","custom":{"x":1},"custom":{"y":2}}"#,
            br#"{"schemaVersion":1,"id":"a","version":"1.0.0","name":"A","n\u0061me":"B"}"#,
        ] {
            assert!(
                FabricExactMod::from_bytes("a", bytes, origin.clone()).is_none(),
                "{}",
                String::from_utf8_lossy(bytes)
            );
        }
        // A repeated key below the root is not a root key, nor is a string value that looks
        // like one.
        for bytes in [
            &br#"{"schemaVersion":1,"id":"a","version":"1.0.0","custom":{"k":{"id":1,"id":2}}}"#[..],
            br#"{"schemaVersion":1,"id":"a","version":"1.0.0","description":"id\":\"x","authors":["id"]}"#,
            br#"{"schemaVersion":1,"id":"a","version":"1.0.0","custom":{"q":["schemaVersion"]}}"#,
        ] {
            assert!(
                FabricExactMod::from_bytes("a", bytes, origin.clone()).is_some(),
                "{}",
                String::from_utf8_lossy(bytes)
            );
        }
        // Fabric's reader takes these leniencies, and the value is what it reads.
        for (bytes, description) in [
            (
                &b"{\"schemaVersion\":1,\"id\":\"a\",\"version\":\"1.0.0\",\"description\":\"tab\there\"}"[..],
                "tab\there",
            ),
            (
                &b"\xef\xbb\xbf{\"schemaVersion\":1,\"id\":\"a\",\"version\":\"1.0.0\",\"description\":\"bom\"}"[..],
                "bom",
            ),
            (
                &br#"{"schemaVersion":1,"id":"a","version":"1.0.0","description":"it\'s"}"#[..],
                "it's",
            ),
        ] {
            let exact = FabricExactMod::from_bytes("a", bytes, origin.clone())
                .unwrap_or_else(|| panic!("{}", String::from_utf8_lossy(bytes)));
            assert_eq!(exact.document["description"], description);
        }
    }

    /// The version texts whose `toString` is surely the text, and the class Fabric builds.
    #[test]
    fn version_display_class_is_conservative() {
        let semantic = Some("net/fabricmc/loader/impl/util/version/SemanticVersionImpl");
        let string = Some("net/fabricmc/loader/impl/util/version/StringVersion");
        for text in [
            "1.0.0",
            "0.20.1",
            "2.3.3+26.3.x",
            "1.0.0-beta.1+b-2",
            "26",
            "1.2.3.4",
        ] {
            assert_eq!(fabric_version_display_class(text), semantic, "{text}");
        }
        // wave-1220 P2: every text `SemanticVersionImpl(text, false)` surely refuses.
        for text in [
            "abc",
            "x",
            "1..0",
            "1.0.",
            ".1",
            "1.0.0-a..b",
            "v1.0.0",
            "1.x",
            "1.0 ",
            "1.0.0-be_ta",
            "4.2.2a",
            "release-3.4.14-7",
        ] {
            assert_eq!(fabric_version_display_class(text), string, "{text:?}");
        }
        // Fabric accepts these (re-spelled, or with an empty part), refuses the empty text, or
        // may read a non-ASCII digit: counted.
        for text in [
            "",
            "2026.01.05",
            "01",
            "1.0.0-",
            "1.0.0+",
            "1.0.0+b+c",
            "1234567890",
            "é",
            "1.\u{0663}",
        ] {
            assert_eq!(fabric_version_display_class(text), None, "{text:?}");
        }
    }

    /// The metadata class reads the key's markers: an id spelled like the tag is still V1.
    #[test]
    fn metadata_class_reads_the_key() {
        for (value, class) in [
            (metadata("builtin", false), V1_MOD_METADATA),
            (metadata("a,builtin", false), V1_MOD_METADATA),
            (metadata("minecraft", true), BUILTIN_METADATA_WRAPPER),
            (metadata("builtin", true), BUILTIN_METADATA_WRAPPER),
        ] {
            let Value::Host(handle) = &value else {
                panic!()
            };
            assert_eq!(handle.class(), Some(class), "{value:?}");
        }
    }

    /// What a crossing is said to answer is what the call then answers, with nothing counted.
    #[test]
    fn a_proven_crossing_is_answered_as_said() {
        const MOD_ORIGIN: &str = "()Lnet/fabricmc/loader/api/metadata/ModOrigin;";
        const META: &str = "()Lnet/fabricmc/loader/api/metadata/ModMetadata;";
        const VERSION: &str = "()Lnet/fabricmc/loader/api/Version;";
        const CUSTOM: &str = "(Ljava/lang/String;)Lnet/fabricmc/loader/api/metadata/CustomValue;";
        const OBJECT: &str = "()Lnet/fabricmc/loader/api/metadata/CustomValue$CvObject;";
        const TYPE: &str = "()Lnet/fabricmc/loader/api/metadata/CustomValue$CvType;";
        const API: &str = "net/fabricmc/loader/api/FabricLoader";
        const SEMANTIC: &str = "net/fabricmc/loader/impl/util/version/SemanticVersionImpl";
        const TEXT: &str = "()Ljava/lang/String;";
        let mut host = host();
        host.set_exact_fabric_builtins(BTreeMap::from([("java".to_owned(), "25".to_owned())]));
        let fabric = host_fabric_runtime::loader();
        let full = metadata("modmeta_full", false);
        let java = metadata("java", true);
        let container = loader::container("modmeta_full", None);
        let nested = origin(
            "modmeta_lib",
            &FabricExactOrigin::Nested {
                parent: "modmeta_full".into(),
                entry: Some("a.jar".into()),
            },
        );
        let object = exact_custom_value(
            "modmeta_full",
            "/modmenu",
            &serde_json::json!({"badges": ["library"]}),
        );
        let version = exact_version("modmeta_min", "1.0.0").unwrap();
        let any = crate::runtime::fabric_version::parse_unbounded(&[text("*")]).unwrap();
        let abstract_metadata = "net/fabricmc/loader/impl/metadata/AbstractModMetadata";
        let rows: Vec<(&Value, MethodRef, Vec<Value>)> = vec![
            (
                &fabric,
                call(API, "isModLoaded", "(Ljava/lang/String;)Z"),
                vec![text("java")],
            ),
            (
                &fabric,
                call(API, "isModLoaded", "(Ljava/lang/String;)Z"),
                vec![Value::Ref(None)],
            ),
            (
                &fabric,
                call(
                    API,
                    "getModContainer",
                    "(Ljava/lang/String;)Ljava/util/Optional;",
                ),
                vec![text("java")],
            ),
            (
                &fabric,
                call(
                    API,
                    "getModContainer",
                    "(Ljava/lang/String;)Ljava/util/Optional;",
                ),
                vec![text("absent")],
            ),
            (
                &fabric,
                call(API, "getAllMods", "()Ljava/util/Collection;"),
                vec![],
            ),
            (
                &fabric,
                call(API, "getEnvironmentType", "()Lnet/fabricmc/api/EnvType;"),
                vec![],
            ),
            (
                &fabric,
                call(API, "isDevelopmentEnvironment", "()Z"),
                vec![],
            ),
            (
                &fabric,
                call(API, "getGameDir", "()Ljava/nio/file/Path;"),
                vec![],
            ),
            (
                &fabric,
                call(API, "getConfigDir", "()Ljava/nio/file/Path;"),
                vec![],
            ),
            (
                &container,
                call(CONTAINER_IMPL, "getMetadata", META),
                vec![],
            ),
            (
                &container,
                call(CONTAINER_IMPL, "getOrigin", MOD_ORIGIN),
                vec![],
            ),
            (&full, call(V1_MOD_METADATA, "getId", TEXT), vec![]),
            (&full, call(V1_MOD_METADATA, "getVersion", VERSION), vec![]),
            (
                &full,
                call(V1_MOD_METADATA, "getProvides", "()Ljava/util/Collection;"),
                vec![],
            ),
            (
                &full,
                call(V1_MOD_METADATA, "getCustomValues", "()Ljava/util/Map;"),
                vec![],
            ),
            (
                &full,
                call(abstract_metadata, "getCustomValue", CUSTOM),
                vec![text("modmenu")],
            ),
            (
                &full,
                call(
                    abstract_metadata,
                    "containsCustomValue",
                    "(Ljava/lang/String;)Z",
                ),
                vec![text("a")],
            ),
            (
                &java,
                call(BUILTIN_METADATA_WRAPPER, "getCustomValue", CUSTOM),
                vec![text("a")],
            ),
            (
                &java,
                call(
                    BUILTIN_METADATA_WRAPPER,
                    "getCustomValues",
                    "()Ljava/util/Map;",
                ),
                vec![],
            ),
            (&nested, call(MOD_ORIGIN_IMPL, "toString", TEXT), vec![]),
            (&object, call(CUSTOM_VALUE_OBJECT, "getType", TYPE), vec![]),
            (
                &object,
                call(CUSTOM_VALUE_IMPL, "getAsObject", OBJECT),
                vec![],
            ),
            (
                &object,
                call(CUSTOM_VALUE_OBJECT, "iterator", "()Ljava/util/Iterator;"),
                vec![],
            ),
            (&version, call(SEMANTIC, "getFriendlyString", TEXT), vec![]),
            (
                &any,
                call(
                    crate::runtime::fabric_version::ANY_PREDICATE,
                    "test",
                    "(Ljava/lang/Object;)Z",
                ),
                vec![version.clone()],
            ),
        ];
        for (receiver, r, args) in rows {
            let said = host
                .fabric_exact_crossing(&r, Some(receiver), &args)
                .unwrap_or_else(|| panic!("not proven: {r:?} {args:?}"));
            let got = host.invoke_instance(&r, receiver, &args).unwrap();
            assert_eq!(host.unknown_host_call_count(), 0, "{r:?}");
            match said {
                FabricExactCrossing::Answer(value) => assert_eq!(got, value, "{r:?}"),
                FabricExactCrossing::Fresh => {
                    assert!(
                        matches!(r.name.as_str(), "getAllMods" | "iterator"),
                        "{r:?}"
                    );
                    assert!(matches!(got, Value::Host(_)), "{r:?} {got:?}");
                }
                other => panic!("{r:?} {other:?}"),
            }
        }
        let instance = call(
            API,
            "getInstance",
            "()Lnet/fabricmc/loader/api/FabricLoader;",
        );
        let parse = call(
            crate::runtime::fabric_version::PREDICATE,
            "parse",
            "(Ljava/lang/String;)Lnet/fabricmc/loader/api/metadata/version/VersionPredicate;",
        );
        for (r, args) in [(instance, vec![]), (parse, vec![text("*")])] {
            let said = host.fabric_exact_crossing(&r, None, &args);
            let got = host.invoke(&r, &args).unwrap();
            assert_eq!(said, Some(FabricExactCrossing::Answer(got)), "{r:?}");
        }
        let field = call(
            "net/fabricmc/loader/FabricLoader",
            "INSTANCE",
            "Lnet/fabricmc/loader/FabricLoader;",
        );
        assert_eq!(
            host.fabric_exact_crossing(&field, None, &[]),
            Some(FabricExactCrossing::Answer(
                host.get_static(&field).unwrap()
            ))
        );
        assert_eq!(host.unknown_host_call_count(), 0);
    }

    /// Every way the same members can count, throw, open a jar or meet a mod's own object.
    #[test]
    fn an_unproven_crossing_says_nothing() {
        const API: &str = "net/fabricmc/loader/api/FabricLoader";
        const VERSION: &str = "()Lnet/fabricmc/loader/api/Version;";
        const CUSTOM: &str = "(Ljava/lang/String;)Lnet/fabricmc/loader/api/metadata/CustomValue;";
        const TEXT: &str = "()Ljava/lang/String;";
        let respelled = r#"{"schemaVersion":1,"id":"respelled","version":"2026.01.05"}"#;
        let mut host = StdHost::default();
        host.set_exact_fabric_mods(BTreeMap::from([(
            "respelled".to_owned(),
            FabricExactMod::from_bytes(
                "respelled",
                respelled.as_bytes(),
                None::<FabricExactOrigin>,
            )
            .unwrap(),
        )]));
        let fabric = host_fabric_runtime::loader();
        let meta = metadata("respelled", false);
        let container = loader::container("respelled", None);
        let any = crate::runtime::fabric_version::parse_unbounded(&[text("*")]).unwrap();
        let uncertain = origin(
            "respelled",
            &FabricExactOrigin::Nested {
                parent: "p".into(),
                entry: None,
            },
        );
        let string = exact_custom_value("respelled", "/s", &serde_json::json!("s"));
        let gone = exact_custom_value("respelled", "/o", &serde_json::json!({}));
        // A mod's own object, whatever Loader class it extends.
        let foreign = Value::Host(HostRef::new(HostKind::JarObject, "demo/Mod#1"));
        let list = "(Ljava/lang/String;Ljava/lang/Class;)Ljava/util/List;";
        let find = "(Ljava/lang/String;)Ljava/util/Optional;";
        let origin_desc = "()Lnet/fabricmc/loader/api/metadata/ModOrigin;";
        let as_object = "()Lnet/fabricmc/loader/api/metadata/CustomValue$CvObject;";
        let test = call(
            crate::runtime::fabric_version::ANY_PREDICATE,
            "test",
            "(Ljava/lang/Object;)Z",
        );
        let rows: Vec<(&Value, MethodRef, Vec<Value>)> = vec![
            // A text is no `Class`, and a `null` key is not asked for here.
            (
                &fabric,
                call(API, "getEntrypointContainers", list),
                vec![text("main"), text("t")],
            ),
            (
                &fabric,
                call(API, "getEntrypointContainers", list),
                vec![Value::Ref(None), Value::Ref(None)],
            ),
            (
                &fabric,
                call(API, "getEntrypoints", list),
                vec![text("main"), text("t")],
            ),
            (
                &fabric,
                call(API, "isModLoaded", "(Ljava/lang/String;)Z"),
                vec![foreign.clone()],
            ),
            (
                &container,
                call(CONTAINER_IMPL, "getOrigin", origin_desc),
                vec![],
            ),
            // The host holds no jar for it.
            (
                &container,
                call(CONTAINER_IMPL, "findPath", find),
                vec![text("a")],
            ),
            (&meta, call(V1_MOD_METADATA, "getVersion", VERSION), vec![]),
            (
                &meta,
                call(V1_MOD_METADATA, "getCustomValue", CUSTOM),
                vec![foreign.clone()],
            ),
            (&meta, call("demo/Metadata", "getId", TEXT), vec![]),
            (&uncertain, call(MOD_ORIGIN_IMPL, "toString", TEXT), vec![]),
            (
                &string,
                call(CUSTOM_VALUE_IMPL, "getAsObject", as_object),
                vec![],
            ),
            (
                &gone,
                call(CUSTOM_VALUE_OBJECT, "iterator", "()Ljava/util/Iterator;"),
                vec![],
            ),
            (&any, test, vec![foreign.clone()]),
            (&foreign, call(V1_MOD_METADATA, "getId", TEXT), vec![]),
            (
                &foreign,
                call("java/util/List", "iterator", "()Ljava/util/Iterator;"),
                vec![],
            ),
        ];
        for (receiver, r, args) in &rows {
            assert_eq!(
                host.fabric_exact_crossing(r, Some(receiver), args),
                None,
                "{r:?}"
            );
        }
        let parse = call(
            crate::runtime::fabric_version::PREDICATE,
            "parse",
            "(Ljava/lang/String;)Lnet/fabricmc/loader/api/metadata/version/VersionPredicate;",
        );
        for argument in [text(">=1"), text(">"), Value::Ref(None)] {
            assert_eq!(host.fabric_exact_crossing(&parse, None, &[argument]), None);
        }
        // The members that count do so: the refusals above are not about spelling.
        counted_once(
            &mut host,
            &meta,
            call(V1_MOD_METADATA, "getVersion", VERSION),
            &[],
        );
        // The interpreter's loader is not the exact one.
        let instance = call(
            API,
            "getInstance",
            "()Lnet/fabricmc/loader/api/FabricLoader;",
        );
        assert!(host.fabric_exact_crossing(&instance, None, &[]).is_some());
        assert_eq!(
            StdHost::default().fabric_exact_crossing(&instance, None, &[]),
            None
        );
    }

    const LOADER_API: &str = "net/fabricmc/loader/api/FabricLoader";
    const LIST_OF: &str = "(Ljava/lang/String;Ljava/lang/Class;)Ljava/util/List;";
    const ENTRY: &str = "net/fabricmc/loader/api/entrypoint/EntrypointContainer";

    fn next() -> MethodRef {
        call("java/util/Iterator", "next", "()Ljava/lang/Object;")
    }

    fn has_next() -> MethodRef {
        call("java/util/Iterator", "hasNext", "()Z")
    }

    fn iterate() -> MethodRef {
        call("java/util/List", "iterator", "()Ljava/util/Iterator;")
    }

    fn provider() -> MethodRef {
        call(
            ENTRY,
            "getProvider",
            "()Lnet/fabricmc/loader/api/ModContainer;",
        )
    }

    /// Two `main` entrypoints of two mods, declared out of mod-id order, and `json` as a third mod.
    fn declaring(json: &str) -> StdHost {
        let mut host = StdHost::new()
            .with_real_fabric_selection()
            .with_mod("aa", "1.0.0")
            .with_mod("bb", "1.0.0")
            .with_fabric_entrypoint("main", "demo.B", "bb")
            .with_fabric_entrypoint("main", "demo.A", "aa");
        let one = |id: &str| {
            exact(
                &format!(r#"{{"schemaVersion":1,"id":"{id}","version":"1.0.0"}}"#),
                FabricExactOrigin::Path(format!("/srv/{id}.jar")),
            )
        };
        // Not `from_bytes`, which refuses schema 0 before a launch gets here.
        let third = FabricExactMod {
            document: serde_json::from_str(json).unwrap(),
            origin: None,
            jar: None,
        };
        host.set_exact_fabric_mods(BTreeMap::from([
            ("aa".to_owned(), one("aa")),
            ("bb".to_owned(), one("bb")),
            ("modmeta_min".to_owned(), third),
        ]));
        host
    }

    /// Make a call that must be proven and must answer as foretold.
    fn proven(
        host: &mut StdHost,
        lists: &mut FabricContainerLists,
        r: &MethodRef,
        receiver: &Value,
        args: &[Value],
    ) -> Value {
        let said = host
            .fabric_exact_crossing(r, Some(receiver), args)
            .or_else(|| host.fabric_containers_crossing(lists, r, Some(receiver), args))
            .unwrap_or_else(|| panic!("not proven: {r:?}"));
        let before = host.unknown_host_call_count();
        let got = host.invoke_instance(r, receiver, args).unwrap();
        assert_eq!(host.unknown_host_call_count(), before, "{r:?}");
        assert!(
            host.fabric_crossing_answered(lists, &said, Some(&got)),
            "{r:?}: {said:?} but {got:?}"
        );
        got
    }

    fn containers(host: &mut StdHost, lists: &mut FabricContainerLists, kind: &str) -> Value {
        let class = host_class::class_value("net/fabricmc/api/ModInitializer");
        proven(
            host,
            lists,
            &call(LOADER_API, "getEntrypointContainers", LIST_OF),
            &host_fabric_runtime::loader(),
            &[text(kind), class],
        )
    }

    #[test]
    fn a_walk_over_the_loaders_containers_is_proven_to_its_end() {
        let mut host = declaring(MINIMAL);
        let mut lists = FabricContainerLists::default();
        let list = containers(&mut host, &mut lists, "main");
        let walk = proven(&mut host, &mut lists, &iterate(), &list, &[]);
        // Another query and another walk in the middle of the first one.
        let mut inner = None;
        for id in ["aa", "bb"] {
            assert_eq!(
                proven(&mut host, &mut lists, &has_next(), &walk, &[]),
                Value::Int(1)
            );
            let entry = proven(&mut host, &mut lists, &next(), &walk, &[]);
            let mod_container = proven(&mut host, &mut lists, &provider(), &entry, &[]);
            assert_eq!(loader::container_id(&mod_container).as_deref(), Some(id));
            let again = containers(&mut host, &mut lists, "main");
            assert_ne!(again, list);
            let other = proven(&mut host, &mut lists, &iterate(), &again, &[]);
            assert_eq!(proven(&mut host, &mut lists, &next(), &other, &[]), {
                let first = inner.get_or_insert_with(|| entry.clone());
                first.clone()
            });
        }
        assert_eq!(
            proven(&mut host, &mut lists, &has_next(), &walk, &[]),
            Value::Int(0)
        );
        // The step that throws is not proven.
        assert_eq!(
            host.fabric_containers_crossing(&lists, &next(), Some(&walk), &[]),
            None
        );
        assert!(host.invoke_instance(&next(), &walk, &[]).is_err());

        // A key without entries: the JDK's one empty list and its one iterator.
        let none = containers(&mut host, &mut lists, "absent");
        assert_eq!(containers(&mut host, &mut lists, "absent"), none);
        let walk = proven(&mut host, &mut lists, &iterate(), &none, &[]);
        assert_eq!(
            proven(&mut host, &mut lists, &has_next(), &walk, &[]),
            Value::Int(0)
        );
        assert_eq!(
            host.fabric_containers_crossing(&lists, &next(), Some(&walk), &[]),
            None
        );
    }

    #[test]
    fn a_list_is_proven_by_its_origin_and_not_its_contents() {
        let mut host = declaring(MINIMAL);
        let mut lists = FabricContainerLists::default();
        let list = containers(&mut host, &mut lists, "main");
        let walk = proven(&mut host, &mut lists, &iterate(), &list, &[]);
        let entry = proven(&mut host, &mut lists, &next(), &walk, &[]);
        // The same call without the ledger, and a list of the same containers made otherwise.
        let unknown = FabricContainerLists::default();
        let same = host.fresh_list(vec![entry.clone()]);
        let same_walk = host.invoke_instance(&iterate(), &same, &[]).unwrap();
        for (lists, r, receiver) in [
            (&unknown, iterate(), &list),
            (&unknown, has_next(), &walk),
            (&unknown, next(), &walk),
            (&unknown, provider(), &entry),
            (&lists, iterate(), &same),
            (&lists, has_next(), &same_walk),
            (&lists, next(), &same_walk),
            // The wrong kind of receiver, and a list no crossing answered.
            (&lists, iterate(), &walk),
            (&lists, next(), &list),
            (&lists, provider(), &list),
        ] {
            assert_eq!(
                host.fabric_containers_crossing(lists, &r, Some(receiver), &[]),
                None,
                "{r:?} {receiver:?}"
            );
        }
        // Other members of the right receivers.
        for (owner, name, desc, receiver) in [
            ("java/util/List", "size", "()I", &list),
            ("java/util/Iterator", "remove", "()V", &walk),
            (ENTRY, "getEntrypoint", "()Ljava/lang/Object;", &entry),
        ] {
            let r = call(owner, name, desc);
            assert_eq!(
                host.fabric_containers_crossing(&lists, &r, Some(receiver), &[]),
                None,
                "{r:?}"
            );
        }
        // Once the list changed, neither it nor its iterator is known any more.
        let Value::Host(handle) = &list else { panic!() };
        host.mutable_collections
            .insert(handle.key().to_owned(), vec![entry.clone(), text("x")]);
        for (r, receiver) in [(iterate(), &list), (has_next(), &walk), (next(), &walk)] {
            assert_eq!(
                host.fabric_containers_crossing(&lists, &r, Some(receiver), &[]),
                None,
                "{r:?}"
            );
        }
        // The container still names its own mod.
        proven(&mut host, &mut lists, &provider(), &entry, &[]);
    }

    #[test]
    fn containers_need_schema_1_mods_and_an_unexposed_storage() {
        let r = call(LOADER_API, "getEntrypointContainers", LIST_OF);
        let fabric = host_fabric_runtime::loader();
        let args = [text("main"), Value::Ref(None)];
        let ask = |host: &StdHost| host.fabric_exact_crossing(&r, Some(&fabric), &args);
        let mut host = declaring(MINIMAL);
        assert!(matches!(
            ask(&host),
            Some(FabricExactCrossing::Containers(held)) if held.len() == 2
        ));
        host.expose_fabric_entrypoint_storage();
        assert_eq!(ask(&host), None);
        // Loader makes an `OldEntry` for a mod like these, and creates it in the query.
        for json in [
            r#"{"schemaVersion":0,"id":"modmeta_min","version":"1.0.0"}"#,
            r#"{"id":"modmeta_min","version":"1.0.0"}"#,
        ] {
            assert_eq!(ask(&declaring(json)), None, "{json}");
        }
        // An entry whose mod is not loaded.
        let host = declaring(MINIMAL).with_fabric_entrypoint("main", "demo.C", "gone");
        assert_eq!(ask(&host), None);
        assert_eq!(ask(&StdHost::new()), None, "not the exact loader");
    }

    #[test]
    fn a_path_lookup_is_proven_up_to_the_open() {
        const FIND: &str = "(Ljava/lang/String;)Ljava/util/Optional;";
        const OWNER: &str = "net/fabricmc/loader/api/ModContainer";
        let jar = |kind| FabricExactJar {
            file: "/srv/min.jar".into(),
            shown: "/horizon/game/mods/min.jar".into(),
            kind,
        };
        let mut host = declaring(MINIMAL);
        let with_jar = exact(MINIMAL, FabricExactOrigin::Path("/srv/min.jar".into()))
            .with_jar(jar(FabricJarKind::Placed));
        host.set_exact_fabric_mods(BTreeMap::from([("modmeta_min".to_owned(), with_jar)]));
        host.set_fabric_builtin_roots(BTreeMap::from([(
            "java".to_owned(),
            jar(FabricJarKind::JavaHome),
        )]));
        let mut lists = FabricContainerLists::default();
        let find = call(OWNER, "findPath", FIND);
        let container = loader::container("modmeta_min", None);
        for name in ["fabric.mod.json", "absent", "../a//b"] {
            let got = proven(&mut host, &mut lists, &find, &container, &[text(name)]);
            let Value::Host(got) = got else { panic!() };
            assert_eq!(fabric_exact_root(&got).unwrap().name.as_deref(), Some(name));
        }
        // A name Loader throws for, the JDK's folder, a mod without a jar, and the other members.
        let java = loader::container("java", None);
        let bare = loader::container("aa", None);
        for (container, r, args) in [
            (&container, find.clone(), vec![Value::Ref(None)]),
            (&container, find.clone(), vec![text("a\0")]),
            (&container, find.clone(), vec![text("\u{FFFD}")]),
            (&container, find.clone(), vec![]),
            (&java, find.clone(), vec![text("absent")]),
            (&bare, find.clone(), vec![text("a")]),
            (
                &container,
                call(OWNER, "getRootPaths", "()Ljava/util/List;"),
                vec![],
            ),
        ] {
            assert_eq!(
                host.fabric_exact_crossing(&r, Some(container), &args),
                None,
                "{r:?} {args:?}"
            );
        }
    }

    #[test]
    fn an_answer_other_than_the_foretold_one_is_told_apart() {
        use FabricExactCrossing::{Answer, Containers, Fresh, Opens, Walk};
        let mut host = declaring(MINIMAL);
        let mut lists = FabricContainerLists::default();
        let list = containers(&mut host, &mut lists, "main");
        let walk = proven(&mut host, &mut lists, &iterate(), &list, &[]);
        let begun = proven(&mut host, &mut lists, &iterate(), &list, &[]);
        let entry = proven(&mut host, &mut lists, &next(), &begun, &[]);
        let other = host.fresh_list(vec![entry.clone()]);
        let other_walk = host.invoke_instance(&iterate(), &other, &[]).unwrap();
        let root = FabricExactRoot {
            member: "findPath".into(),
            id: "aa".into(),
            jar: FabricExactJar {
                file: "/a".into(),
                shown: "/b".into(),
                kind: FabricJarKind::Placed,
            },
            name: Some("x".into()),
        };
        let held = lists.0.len();
        for (said, answer) in [
            (Answer(Value::Int(1)), Some(&Value::Int(0))),
            (Answer(Value::Int(1)), None),
            (Containers(vec![entry.clone()]), Some(&list)),
            (Containers(vec![]), Some(&other)),
            (Containers(vec![entry.clone()]), None),
            (Walk(list.clone()), Some(&begun)),
            (Walk(list.clone()), Some(&other_walk)),
            (Walk(other.clone()), Some(&other_walk)),
            (Walk(list.clone()), None),
            (Opens(root), Some(&list)),
        ] {
            assert!(
                !host.fabric_crossing_answered(&mut lists, &said, answer),
                "{said:?} {answer:?}"
            );
        }
        assert_eq!(lists.0.len(), held, "a wrong list is not kept");
        assert!(host.fabric_crossing_answered(&mut lists, &Walk(list), Some(&walk)));
        assert!(host.fabric_crossing_answered(&mut lists, &Fresh, None));
    }

    /// Without the launcher's table (the interpreter) nothing changes.
    #[test]
    fn interpreter_mode_is_untouched() {
        let mut host = StdHost::default();
        let container = loader::container("modmeta_full", Some("1.0.0"));
        let r = call(
            "net/fabricmc/loader/api/ModContainer",
            "getMetadata",
            "()Lnet/fabricmc/loader/api/metadata/ModMetadata;",
        );
        assert!(host.fabric_exact_instance(&r, &container, &[]).is_none());
    }

    #[test]
    fn custom_value_models_all_six_types_singletons_and_errors() {
        const CV_GET: &str = "(Ljava/lang/String;)Lnet/fabricmc/loader/api/metadata/CustomValue;";
        let doc_a = r#"{"schemaVersion":1,"id":"mod_a","version":"1.0.0","custom":{"o":{"k/1~2":"hi","n":42.5,"t":true,"f":false,"z":null},"arr":[1,true,null]}}"#;
        let doc_b = r#"{"schemaVersion":1,"id":"mod_b","version":"1.0.0","custom":{"t":true,"f":false,"z":null}}"#;
        let mut host = StdHost::default();
        host.set_exact_fabric_mods(BTreeMap::from([
            (
                "mod_a".to_owned(),
                exact(doc_a, FabricExactOrigin::Path("/mods/a.jar".into())),
            ),
            (
                "mod_b".to_owned(),
                exact(doc_b, FabricExactOrigin::Path("/mods/b.jar".into())),
            ),
        ]));
        let ma = metadata("mod_a", false);
        let mb = metadata("mod_b", false);
        let obj = answer(
            &mut host,
            &ma,
            call(V1_MOD_METADATA, "getCustomValue", CV_GET),
            &[text("o")],
        );
        assert_eq!(
            answer(
                &mut host,
                &obj,
                call(
                    CUSTOM_VALUE_OBJECT,
                    "getType",
                    "()Lnet/fabricmc/loader/api/metadata/CustomValue$CvType;"
                ),
                &[]
            ),
            cv_type_enum("OBJECT")
        );
        assert_eq!(
            answer(
                &mut host,
                &obj,
                call(
                    CUSTOM_VALUE_IMPL,
                    "getAsObject",
                    "()Lnet/fabricmc/loader/api/metadata/CustomValue$CvObject;"
                ),
                &[]
            ),
            obj
        );
        assert_eq!(
            answer(
                &mut host,
                &obj,
                call(CUSTOM_VALUE_OBJECT, "size", "()I"),
                &[]
            ),
            Value::Int(5)
        );
        assert_eq!(
            answer(
                &mut host,
                &obj,
                call(CUSTOM_VALUE_OBJECT, "containsKey", "(Ljava/lang/String;)Z"),
                &[text("k/1~2")]
            ),
            Value::Int(1)
        );
        assert_eq!(
            answer(
                &mut host,
                &obj,
                call(CUSTOM_VALUE_OBJECT, "containsKey", "(Ljava/lang/String;)Z"),
                &[Value::Ref(None)]
            ),
            Value::Int(0)
        );
        let s = answer(
            &mut host,
            &obj,
            call(CUSTOM_VALUE_OBJECT, "get", CV_GET),
            &[text("k/1~2")],
        );
        assert_eq!(
            answer(
                &mut host,
                &s,
                call(CUSTOM_VALUE_IMPL, "getAsString", "()Ljava/lang/String;"),
                &[]
            ),
            text("hi")
        );
        let n = answer(
            &mut host,
            &obj,
            call(CUSTOM_VALUE_OBJECT, "get", CV_GET),
            &[text("n")],
        );
        assert_eq!(
            answer(
                &mut host,
                &n,
                call(CUSTOM_VALUE_IMPL, "getAsNumber", "()Ljava/lang/Number;"),
                &[]
            ),
            Value::Float(42.5)
        );
        // Boolean true/false and null are global singletons across mods.
        for (k, expected_b) in [("t", Some(1)), ("f", Some(0)), ("z", None)] {
            let va = answer(
                &mut host,
                &obj,
                call(CUSTOM_VALUE_OBJECT, "get", CV_GET),
                &[text(k)],
            );
            let vb = answer(
                &mut host,
                &mb,
                call(V1_MOD_METADATA, "getCustomValue", CV_GET),
                &[text(k)],
            );
            assert_eq!(va, vb, "singleton {k}");
            if let Some(b) = expected_b {
                assert_eq!(
                    answer(
                        &mut host,
                        &va,
                        call(CUSTOM_VALUE_IMPL, "getAsBoolean", "()Z"),
                        &[]
                    ),
                    Value::Int(b)
                );
            }
        }
        // Wrong conversion throws Fabric 0.20.1's exact ClassCastException message.
        let err = host
            .fabric_exact_instance(
                &call(CUSTOM_VALUE_IMPL, "getAsString", "()Ljava/lang/String;"),
                &n,
                &[],
            )
            .unwrap()
            .unwrap_err();
        assert!(
            matches!(
                err,
                NativeError::UncaughtException { ref class, ref message, .. }
                if class == "java/lang/ClassCastException" && message.as_deref() == Some("can't convert NUMBER to String")
            ),
            "{err:?}"
        );
        // Array bounds and iterator entries.
        let arr = answer(
            &mut host,
            &ma,
            call(V1_MOD_METADATA, "getCustomValue", CV_GET),
            &[text("arr")],
        );
        assert_eq!(
            answer(
                &mut host,
                &arr,
                call(CUSTOM_VALUE_ARRAY, "size", "()I"),
                &[]
            ),
            Value::Int(3)
        );
        let oob = host
            .fabric_exact_instance(
                &call(
                    CUSTOM_VALUE_ARRAY,
                    "get",
                    "(I)Lnet/fabricmc/loader/api/metadata/CustomValue;",
                ),
                &arr,
                &[Value::Int(3)],
            )
            .unwrap()
            .unwrap_err();
        assert!(
            matches!(
                oob,
                NativeError::UncaughtException { ref class, ref message, .. }
                if class == "java/lang/IndexOutOfBoundsException"
                    && message.as_deref() == Some("Index 3 out of bounds for length 3")
            ),
            "{oob:?}"
        );
        let Value::Host(arr_iter) = answer(
            &mut host,
            &arr,
            call(CUSTOM_VALUE_ARRAY, "iterator", "()Ljava/util/Iterator;"),
            &[],
        ) else {
            panic!("expected iter handle");
        };
        assert!(matches!(
            host.fabric_exact_custom_iter_entries(&arr_iter),
            Some(FabricExactCustomIterEntries::Array(items)) if items.len() == 3
        ));
        assert_eq!(host.unknown_host_call_count(), 0);
    }

    #[test]
    fn exact_builtins_answer_minecraft_java_and_raw_game_version() {
        let mut host = StdHost::default();
        host.set_exact_fabric_mods(BTreeMap::new());
        host.set_exact_fabric_builtins(BTreeMap::from([
            ("minecraft".to_owned(), "26.3".to_owned()),
            ("java".to_owned(), "25".to_owned()),
        ]));
        let mc = metadata("minecraft", true);
        let jv = metadata("java", true);
        assert_eq!(
            answer(
                &mut host,
                &mc,
                call(BUILTIN_METADATA_WRAPPER, "getType", "()Ljava/lang/String;"),
                &[]
            ),
            text("builtin")
        );
        assert_eq!(
            answer(
                &mut host,
                &mc,
                call(BUILTIN_METADATA_WRAPPER, "getName", "()Ljava/lang/String;"),
                &[]
            ),
            text("Minecraft")
        );
        assert_eq!(
            answer(
                &mut host,
                &mc,
                call(
                    BUILTIN_METADATA_WRAPPER,
                    "getDescription",
                    "()Ljava/lang/String;"
                ),
                &[]
            ),
            text("")
        );
        assert_eq!(
            answer(
                &mut host,
                &mc,
                call(BUILTIN_METADATA_WRAPPER, "getSchemaVersion", "()I"),
                &[]
            ),
            Value::Int(i32::MAX)
        );
        assert_eq!(
            answer(
                &mut host,
                &mc,
                call(
                    BUILTIN_METADATA_WRAPPER,
                    "getEnvironment",
                    "()Lnet/fabricmc/loader/api/metadata/ModEnvironment;"
                ),
                &[]
            ),
            Value::Ref(Some(
                "enum/net/fabricmc/loader/api/metadata/ModEnvironment/UNIVERSAL".into()
            ))
        );
        let mc_ver = answer(
            &mut host,
            &mc,
            call(
                BUILTIN_METADATA_WRAPPER,
                "getVersion",
                "()Lnet/fabricmc/loader/api/Version;",
            ),
            &[],
        );
        assert!(
            matches!(mc_ver, Value::Host(ref h) if h.class() == Some("net/fabricmc/loader/impl/util/version/SemanticVersionImpl"))
        );
        let jv_ver = answer(
            &mut host,
            &jv,
            call(
                BUILTIN_METADATA_WRAPPER,
                "getVersion",
                "()Lnet/fabricmc/loader/api/Version;",
            ),
            &[],
        );
        assert!(
            matches!(jv_ver, Value::Host(ref h) if h.class() == Some("net/fabricmc/loader/impl/util/version/SemanticVersionImpl"))
        );
        assert_eq!(
            host.exact_container_version("minecraft"),
            Some(Some("26.3".into()))
        );
        assert_eq!(
            host.exact_container_version("java"),
            Some(Some("25".into()))
        );
        // `FabricLoader#getRawGameVersion` answers on both API and legacy owners.
        let fl = Value::Host(HostRef::new(HostKind::FabricLoaderInstance, ""));
        for owner in LOADER_OWNERS {
            assert_eq!(
                answer(
                    &mut host,
                    &fl,
                    call(owner, "getRawGameVersion", "()Ljava/lang/String;"),
                    &[]
                ),
                text("26.3")
            );
        }
        assert_eq!(host.unknown_host_call_count(), 0);
        // `java` getName reads host `java.vm.name` and stays counted.
        counted_once(
            &mut host,
            &jv,
            call(BUILTIN_METADATA_WRAPPER, "getName", "()Ljava/lang/String;"),
            &[],
        );
    }

    #[test]
    fn only_exact_loader_mod_lists_cross_as_real_jdk_lists() {
        let mut h = host();
        let fl = Value::Host(HostRef::new(HostKind::FabricLoaderInstance, ""));
        let all = call(LOADER_OWNERS[0], "getAllMods", "()Ljava/util/Collection;");
        let list = answer(&mut h, &fl, all.clone(), &[]);
        let expected = h.fabric_containers();
        assert!(!expected.is_empty());
        for owner in LOADER_OWNERS {
            let r = call(owner, "getAllMods", "()Ljava/util/Collection;");
            let next = answer(&mut h, &fl, r.clone(), &[]);
            assert_ne!(list, next);
            assert_eq!(
                h.fabric_exact_mod_list(&r, &fl, &next).unwrap(),
                FabricExactModList::All(expected.clone())
            );
        }
        for wrong in [
            call("example/Loader", "getAllMods", "()Ljava/util/Collection;"),
            call(LOADER_OWNERS[0], "other", "()Ljava/util/Collection;"),
            call(LOADER_OWNERS[0], "getAllMods", "()Ljava/util/List;"),
        ] {
            assert!(h.fabric_exact_mod_list(&wrong, &fl, &list).is_none());
        }
        let arbitrary = h.fresh_list(vec![text("x")]);
        let unrelated = h.unmodifiable_view("list", &arbitrary).unwrap();
        assert!(h.fabric_exact_mod_list(&all, &fl, &unrelated).is_none());
        assert!(h.fabric_exact_mod_list(&all, &fl, &arbitrary).is_none());
        assert!(h.fabric_exact_mod_list(&all, &fl, &text("x")).is_none());
        assert!(h.fabric_exact_mod_list(&all, &expected[0], &list).is_none());
        h.fabric_exact = None;
        assert!(h.fabric_exact_mod_list(&all, &fl, &list).is_none());
    }

    #[test]
    fn contained_mods_follow_the_resolver_and_count_missing_rows() {
        let mut h = host();
        h.set_exact_fabric_children(BTreeMap::from([
            (
                "fabricloader".into(),
                vec![
                    "java".into(),
                    "missing".into(),
                    "minecraft".into(),
                    "java".into(),
                ],
            ),
            ("java".into(), vec![]),
            ("minecraft".into(), vec!["missing".into()]),
        ]));
        let parent = h.fabric_container("fabricloader");
        let java = h.fabric_container("java");
        let minecraft = h.fabric_container("minecraft");
        let missing = h.fabric_container("mixinextras");
        for owner in CONTAINER_OWNERS {
            let r = call(owner, "getContainedMods", "()Ljava/util/Collection;");
            let response = answer(&mut h, &parent, r.clone(), &[]);
            assert_ne!(response, answer(&mut h, &parent, r.clone(), &[]));
            assert_eq!(
                h.fabric_exact_mod_list(&r, &parent, &response),
                Some(FabricExactModList::Contained {
                    entries: vec![java.clone(), minecraft.clone(), java.clone()],
                    capacity: 4,
                })
            );
            assert!(h.fabric_exact_mod_list(&r, &java, &response).is_none());
            let empty = answer(&mut h, &java, r.clone(), &[]);
            assert_eq!(empty, answer(&mut h, &java, r.clone(), &[]));
            let unresolved = answer(&mut h, &minecraft, r.clone(), &[]);
            assert_ne!(empty, unresolved);
            for (value, receiver, capacity) in [(&empty, &java, 0), (&unresolved, &minecraft, 1)] {
                assert_eq!(
                    h.fabric_exact_mod_list(&r, receiver, value),
                    Some(FabricExactModList::Contained {
                        entries: vec![],
                        capacity
                    })
                );
            }
            counted_once(&mut h, &missing, r, &[]);
        }
        h.set_exact_fabric_mods(BTreeMap::new());
        counted_once(
            &mut h,
            &java,
            call(
                CONTAINER_IMPL,
                "getContainedMods",
                "()Ljava/util/Collection;",
            ),
            &[],
        );
    }

    #[test]
    fn the_containing_mod_follows_the_resolver_and_counts_missing_rows() {
        let mut h = host();
        h.set_exact_fabric_containing(BTreeMap::from([
            ("fabricloader".into(), None),
            ("java".into(), Some("fabricloader".into())),
            ("minecraft".into(), Some("missing".into())),
        ]));
        let root = h.fabric_container("fabricloader");
        let nested = h.fabric_container("java");
        let unresolved = h.fabric_container("minecraft");
        // `modmeta_lib` has a `NESTED` origin here and no row: the origin never stands in for one.
        let missing = loader::container("modmeta_lib", None);
        for (counted, owner) in CONTAINER_OWNERS.iter().enumerate() {
            let r = call(owner, "getContainingMod", "()Ljava/util/Optional;");
            assert_eq!(answer(&mut h, &root, r.clone(), &[]), empty_optional());
            // The very container `getModContainer` answers.
            assert_eq!(
                answer(&mut h, &nested, r.clone(), &[]),
                optional_wrap(root.clone())
            );
            assert_eq!(
                answer(&mut h, &unresolved, r.clone(), &[]),
                empty_optional()
            );
            assert_eq!(h.unknown_host_call_count(), counted);
            counted_once(&mut h, &missing, r, &[]);
        }
        // Another selection drops the rows of the last one.
        h.set_exact_fabric_mods(BTreeMap::new());
        counted_once(
            &mut h,
            &root,
            call(CONTAINER_IMPL, "getContainingMod", "()Ljava/util/Optional;"),
            &[],
        );
    }

    struct Lines;
    impl Lines {
        /// `Lines.CUSTOM` in `tests/modmeta/Lines.java`.
        const CUSTOM: [&'static str; 4] = ["modmenu", "a", "missing", ""];
    }
}

//! Per-version class-file digests for the declared Fabric API 0.168.0+26.3 runtime.
//!
//! Fabric API 0.168.0+26.3 is part of the declared launch surface (alongside Minecraft 26.3 and
//! Fabric Loader 0.20.1). Every table here is keyed strictly to that declared Fabric API version:
//! callers verify the exact SHA-256 of each class file present in the launch jars and refuse
//! whenever a class is absent, versioned, or has any other digest.
//!
//! No third-party mod of any pack may appear in this module.

use crate::runtime::helper_mixins::Pin;

/// Fabric Resource Loader (`fabric-resource-loader-v1` 3.1.2, shipped in Fabric API 0.168.0+26.3):
/// the three classes that load mod `assets/<ns>/lang/en_us.json` files into `Language.loadDefault`
/// on a dedicated server (`server_language.rs`).
pub(crate) const SERVER_LANGUAGE_MIXIN: &str =
    "net/fabricmc/fabric/mixin/resource/server/LanguageMixin";
pub(crate) const SERVER_LANGUAGE_UTIL: &str =
    "net/fabricmc/fabric/impl/resource/ServerLanguageUtil";
pub(crate) const MOD_NIO_PACK_RESOURCES: &str =
    "net/fabricmc/fabric/impl/resource/pack/ModNioPackResources";

pub(crate) const SERVER_LANGUAGE_CLASSES: [(&str, &str); 3] = [
    (
        SERVER_LANGUAGE_MIXIN,
        "3e471fdaa202f997bdcb32d96a58a78673371ecab498ad233770af7124d81dac",
    ),
    (
        SERVER_LANGUAGE_UTIL,
        "414f5f72a4182053500066d8a357ab3b5a856e38cd484d3266a0843082d0d1d9",
    ),
    (
        MOD_NIO_PACK_RESOURCES,
        "f77a3cd7cce908d1bbfc72159807c81527c866fff7f26661023ff80f3a601624",
    ),
];

/// Fabric Registry Sync (`fabric-registry-sync-v0`, shipped in Fabric API 0.168.0+26.3):
/// at the tail of `Blocks.<clinit>`, registers a `RegistryEntryAddedCallback` on
/// `BuiltInRegistries.BLOCK` that only calls `BlockState.initCache()` on later blocks' states.
/// Leaves every vanilla block's registration order and class unchanged (`closed_registry.rs`).
pub(crate) const BLOCKS_MIXINS: &[Pin] = &[Pin {
    target: "net/minecraft/world/level/block/Blocks",
    mixin: "net/fabricmc/fabric/mixin/registry/sync/BlocksMixin",
    sha256: "acd41f68ad1fef8656e00b328ca8e37b33dddbb67959cf01fba664cffd4e7249",
    declared: &[],
    used: &[],
    refmap: None,
    opened: None,
}];

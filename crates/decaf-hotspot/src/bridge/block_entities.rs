//! Exact MC 26.3 `BlockEntityType` / `FabricBlockEntityTypeBuilder` / `ExtendedBlockEntityType`
//! builders on HotSpot, plus the server-side `BlockEntityBuilders` parent-constructor hook.
//!
//! * When `BlockEntityBuilders` is active on the server (`fabric`), `FabricBlockEntityTypeBuilder`
//!   and `ExtendedBlockEntityType` are loader-local classes; only `super(factory, blocks)` enters
//!   the shim `BlockEntityType.<init>`, where [`constructor`] + [`State::block_entity_fields`]
//!   retain its count and recover the three verified fields (`builtInRegistryHolder`, `factory`,
//!   `validBlocks`) for the pinned mutable-set product.
//! * When `FabricBlockEntityTypeBuilder` / `ExtendedBlockEntityType` / `BlockEntityType` run via
//!   the pinned shims (e.g. `fabric-client`), [`State::block_entity_answer`]
//!   reproduces the exact 26.3 + Fabric API 24.1.15 bytecode:
//!   - Independent `HashSet` block snapshots across repeated `build()` calls on a single builder;
//!   - Exact null-argument `NullPointerException`s (`create(f, null)`, `build()` with `factory == null`,
//!     `addBlocks((Block[]) null)`, `addBlocks((Collection) null)`,
//!     `isValid(null)`);
//!   - Standard JDK collection whitelist on `addBlocks(Collection)` and `BlockEntityType.<init>`
//!     (never invoking arbitrary mod iterators);
//!   - Placeholder refusal on every stored operand;
//!   - `counted_numeric_answered` tainting on `canPotentiallyExecuteCommands(boolean)` so an
//!     unproven boolean read via `onlyOpCanSetNbt()` counts;
//!   - Strict Mixin honesty: any selected Mixin on `FabricBlockEntityTypeBuilder`,
//!     `ExtendedBlockEntityType`, or `FabricBlockEntityType` causes the call to count
//!     (`Fail::Counted`). On mod-made types, a `BlockEntityType` Mixin causes `isValid`,
//!     `addValidBlock`, `ExtendedBlockEntityType.<init>`, and `super.onlyOpCanSetNbt()` to count;
//!     `build()` and a direct `BlockEntityType.<init>` proceed only if every selected Mixin
//!     targeting `BlockEntityType` matches its audited SHA-256 digest and M1 confirms the same
//!     live membership, and still record 1 count for
//!     `BlockEntityType#<init>(BlockEntitySupplier, Set)V` matching `BlockEntityBuilders`;
//!   - A direct `new BlockEntityType(factory, set)` proceeds only for that exact class, inside a
//!     main initializer that pinned registry sync runs before the freeze. Without a modeled
//!     intrusive holder (a client) it keeps its count, and so does `builtInRegistryHolder()`.
//! * A direct `addValidBlock` on vanilla `SIGN` or `HANGING_SIGN` can return before the freeze
//!   under the audited Fabric extension. The block must be an identity key. Each addition counts
//!   as undelivered. There is no inferred vanilla set and `isValid` remains unanswered. A widened
//!   access to the set of `BEEHIVE` is `valid_blocks.rs`'s.

use super::*;
use horizon_native_java::MethodRef;
use horizon_native_java::entity_builder::VotePair;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

pub(super) const OWNER: &str = "net/minecraft/world/level/block/entity/BlockEntityType";
pub(super) const BLOCK_ENTITY_TYPES: &str =
    "net/minecraft/world/level/block/entity/BlockEntityTypes";
pub(super) const FABRIC_BUILDER: &str =
    "net/fabricmc/fabric/api/object/builder/v1/block/entity/FabricBlockEntityTypeBuilder";
pub(super) const FABRIC_TYPE: &str =
    "net/fabricmc/fabric/api/object/builder/v1/block/entity/FabricBlockEntityType";
pub(super) const EXTENDED: &str = "net/fabricmc/fabric/impl/object/builder/ExtendedBlockEntityType";
const FACTORY: &str =
    "net/fabricmc/fabric/api/object/builder/v1/block/entity/FabricBlockEntityTypeBuilder$Factory";
const FACTORY_DESC: &str =
    "Lnet/fabricmc/fabric/api/object/builder/v1/block/entity/FabricBlockEntityTypeBuilder$Factory;";
const SUPPLIER_CLASS: &str =
    "net/minecraft/world/level/block/entity/BlockEntityType$BlockEntitySupplier";
const SUPPLIER: &str =
    "Lnet/minecraft/world/level/block/entity/BlockEntityType$BlockEntitySupplier;";
const BLOCK_ENTITY: &str = "net/minecraft/world/level/block/entity/BlockEntity";
const BLOCK_POS: &str = "net/minecraft/core/BlockPos";
const HOLDER: &str = "Lnet/minecraft/core/Holder$Reference;";
const BLOCK: &str = "net/minecraft/world/level/block/Block";
const BLOCK_DESC: &str = "Lnet/minecraft/world/level/block/Block;";
const BLOCK_STATE: &str = "net/minecraft/world/level/block/state/BlockState";
const BLOCK_STATE_DESC: &str = "Lnet/minecraft/world/level/block/state/BlockState;";
const BE_INIT_DESC: &str = "(Lnet/minecraft/world/level/block/entity/BlockEntityType$BlockEntitySupplier;Ljava/util/Set;)V";
const EXTENDED_INIT_DESC: &str = "(Lnet/minecraft/world/level/block/entity/BlockEntityType$BlockEntitySupplier;Ljava/util/Set;Ljava/lang/Boolean;)V";

/// `Handles::record` kinds (disjoint from `item_values::kind` `1..=9`).
const KIND_BUILDER: u8 = 20;
const KIND_BUILDER_UNCERTAIN_OP: u8 = 21;
// The verified loader-local implementation owns its own methods. The bridge only
// supplies the holder set by the counted parent constructor.
const KIND_LOADER_PRODUCT: u8 = 22;
const KIND_EXTENDED_BE_TYPE: u8 = 23;
const KIND_EXTENDED_BE_TYPE_UNCERTAIN_OP: u8 = 24;
// 25 and 26 belong to `entity_data`.
const KIND_BE_TYPE: u8 = 27;

/// Audited Fabric API `EntityTypeBuilderMixin` (24.1.12 / 24.1.15): only intercepts Fabric child
/// builders in `build(ResourceKey)`; no-op for pure vanilla `EntityType$Builder` chains.
const ENTITY_TYPE_BUILDER_MIXIN_CLASS: &str =
    "net.fabricmc.fabric.mixin.object.builder.EntityTypeBuilderMixin";
const ENTITY_TYPE_BUILDER_MIXIN_SHA256: &str =
    "75466f32a4b861457a9ede0fb66836a1a3bb2af3636b75e628c048605627b52b";

/// Audited mixins targeting `BlockEntityType` whose `<init>` effects are fully accounted for when
/// `FabricBlockEntityTypeBuilder.build()` snapshots `validBlocks` into a mutable `HashSet` and
/// counts `BlockEntityType#<init>`.
const AUDITED_BLOCK_ENTITY_INIT_MIXINS: &[(&str, &str)] = &[
    // Wraps `validBlocks` into a mutable `HashSet` at `<init>` RETURN + adds `addValidBlock`.
    (
        "net.fabricmc.fabric.mixin.object.builder.BlockEntityTypeMixin",
        "23504de0aefdaadbba6fe749d811db6d1075717c2a561bbedf0e3b3d5380221f",
    ),
    // `@Accessor("validBlocks") Set<Block> getBlocks()` — zero `<init>` effect.
    (
        "net.fabricmc.fabric.mixin.lookup.BlockEntityTypeAccessor",
        "6d0f1a5c757a33255a33101a2b0ff765d1eac30f4a7407ba1aa637a409cc8963",
    ),
    // Injects into `isValid` + `@Unique` null-initialized field — zero `<init>` effect.
    (
        "de.ambertation.wover.block.mixin.trait.BlockEntityTypeMixin",
        "519229074e0dd67a48c5078d38da92907e41cba6bd2438132de5d486e0557f18",
    ),
    // `@WrapOperation` on `isValid` + `@Unique` null-initialized fields — zero `<init>` effect.
    (
        "snownee.kiwi.mixin.customization.BlockEntityTypeMixin",
        "8ad233ea0a598784f1ac2fdfe268dba55420405f2d6242581644c79465e50c7d",
    ),
    // Client-only `@Unique` `sodium$renderPredicates = new BlockEntityRenderPredicate[0]` — zero MC state effect.
    (
        "net.caffeinemc.mods.sodium.mixin.core.render.BlockEntityTypeMixin",
        "6623d4caafc0e8a8dcff42627e28cfe3edf3863c1e3fa0f39d023720b74c4f31",
    ),
];

/// Audited filter-only `IMixinConfigPlugin`s on configs declaring audited `BlockEntityType` mixins:
/// both bytecode-verified (`javap -c -p`): `getRefMapperConfig() == null`, `getMixins() == null`,
/// and `acceptTargets` / `preApply` / `postApply` are pure no-op returns.
const AUDITED_BLOCK_ENTITY_PLUGINS: &[(&str, &str)] = &[
    (
        "snownee.kiwi.mixin.MixinPlugin",
        "7729b13fee3f03af281ca8f132ecaa6fa91ae95b2fb0687e7ff70ef802d68998",
    ),
    (
        "net.caffeinemc.mods.sodium.mixin.SodiumMixinPlugin",
        "8f38c5a693a039f0e2f51cb6cbc72e2362c69004acf0ca5937d5a15c0c696e01",
    ),
];

/// The one plugin accepted on a config with a `MobCategory` Mixin. `javap -c -p`: `getMixins` and
/// `getRefMapperConfig` answer null, `acceptTargets`, `preApply` and `postApply` only return.
/// `shouldApplyMixin` can still leave the Mixin out, which that proof allows for.
const AUDITED_CATEGORY_PLUGINS: &[(&str, &str)] = &[(
    "me.wesley1808.servercore.mixin.ServerCoreMixinPlugin",
    "0e6ddc8d3c66c7e5826831845e0da41f6594b758a128d207419083b081e33cf6",
)];

/// The plugins accepted on a config with a Mixin of `entity_builder::HelperEdit`. `javap -c -p`:
/// `getMixins` answers null, `acceptTargets` and `preApply` only return, and `postApply` changes
/// no target of that proof. ModernFix names a refmap its jar does not have, the others none. Each
/// decides `shouldApplyMixin` by the mod's options, which the proof allows for.
const AUDITED_HELPER_PLUGINS: &[(&str, &str)] = &[
    (
        "com.ishland.c2me.opts.allocs.MixinPlugin",
        "8f87c3a05dbe39d051b81cc1ee69079b008c4847e486471e787b9c3366a3c280",
    ),
    (
        "com.ishland.c2me.base.common.ModuleMixinPlugin",
        "d4c8f31d4fba90a52962fb0e570e0eb585eebd4cc6ad1da5d2913943d687b585",
    ),
    (
        "com.ishland.c2me.base.TheMixinPlugin",
        "7df100d2d4f9bbe41020679fcd75a3c4bf10fb8a4ed0f4f3690c48e752117c5d",
    ),
    (
        "com.seibel.distanthorizons.fabric.mixins.FabricMixinPlugin",
        "656524064a603c7d7208e2727852c65b287b032104362892b12ee7641325d280",
    ),
    (
        "com.supermartijn642.core.mixin.CoreLibMixinPlugin",
        "e5679f5975702d94b2046d5d6915f554e2c9b771ed18e12fa512b2646fe6c9c6",
    ),
    (
        "net.caffeinemc.mods.lithium.common.LithiumMixinPlugin",
        "87087f497d8922af899f6f533ce3967fdf13d5f5633b78f9d078a7fcc568da01",
    ),
    (
        "org.embeddedt.modernfix.core.ModernFixMixinPlugin",
        "06001ab49517d67716a3c6815475fb01c2b20bd48f0cc9dcf538096181f8cf12",
    ),
];

const SQUARED_CANCEL: &str = "com.bawnorton.mixinsquared.canceller.ExtensionCancelApplication";
const SQUARED_ADJUST: &str = "com.bawnorton.mixinsquared.adjuster.ExtensionAnnotationAdjust";
const MIXIN_CONSTRAINTS: &str = "com.moulberry.mixinconstraints.mixin.ConstraintsMixinExtension";

/// The registrar that each MixinSquared extension asks, and the field with what is registered.
const EXTENSION_REGISTRARS: [(&str, &str, &str); 2] = [
    (
        SQUARED_CANCEL,
        "com.bawnorton.mixinsquared.canceller.MixinCancellerRegistrar",
        "cancellers",
    ),
    (
        SQUARED_ADJUST,
        "com.bawnorton.mixinsquared.adjuster.MixinAnnotationAdjusterRegistrar",
        "adjusters",
    ),
];

/// Audited live non-builtin Mixin `IExtension`s, each with its
/// helper classes whose bytes are also SHA-256 verified and checked against self-targeting.
const AUDITED_EXTENSIONS: &[(&str, &[&str])] = &[
    (
        SQUARED_CANCEL,
        &[
            "com.bawnorton.mixinsquared.canceller.MixinCancellerRegistrar",
            "com.bawnorton.mixinsquared.reflection.TargetClassContextExtension",
            "com.bawnorton.mixinsquared.reflection.FieldReference",
        ],
    ),
    (
        SQUARED_ADJUST,
        &[
            "com.bawnorton.mixinsquared.adjuster.MixinAnnotationAdjusterRegistrar",
            "com.bawnorton.mixinsquared.adjuster.tools.AdjustableAnnotationNode",
            "com.bawnorton.mixinsquared.reflection.TargetClassContextExtension",
            "com.bawnorton.mixinsquared.reflection.FieldReference",
            "com.bawnorton.mixinsquared.reflection.MixinInfoExtension",
            "com.bawnorton.mixinsquared.reflection.StateExtension",
        ],
    ),
    (
        MIXIN_CONSTRAINTS,
        &["com.moulberry.mixinconstraints.util.MixinHacks"],
    ),
    ("me.lucko.spark.fabric.plugin.FabricSparkMixinPlugin", &[]),
    (
        "fudge.notenoughcrashes.stacktrace.SourceMapPlugin$Capture",
        &[],
    ),
    (
        "xaeroplus.util.compat.GuiMapAsmWorkaroundMixinPlugin$ComputeLimitsExtension",
        &[],
    ),
    (
        "com.ishland.c2me.fixes.worldgen.threading_issues.MixinPlugin$1",
        &[],
    ),
];

/// Pinned SHA-256 digests for [`AUDITED_EXTENSIONS`] and their helpers (MixinSquared 0.3.3 /
/// 0.3.7-beta.1, mixinconstraints 1.0.9 / 1.1.0, spark, Not Enough Crashes, XaeroPlus, c2me).
const AUDITED_EXTENSION_PINS: &[(&str, &[&str])] = &[
    (
        SQUARED_CANCEL,
        &[
            "a071595b1adcfdba8c6cf8a692e204e10006516bb5d0610e289e53fc651d8788",
            "2077d6afcb2152dd84b42d81def64df8603d4f9226d7cc3b493ba080807db0e2",
        ],
    ),
    (
        "com.bawnorton.mixinsquared.canceller.MixinCancellerRegistrar",
        &[
            "3174027ffca0a62a8a5f8716e9e4c249b30f593b6f0217992d5aacb8809fede1",
            "f7b9dad03fea32a3d5eacecb9d702139d47ebd8db19260381a05d895af2304d8",
        ],
    ),
    (
        SQUARED_ADJUST,
        &[
            "07512ca17a753e1ffb85fed378d5d72072eccb327b4cbd0534f916f402f42d16",
            "de5eb9e80f3baa109c98abb76d4c408e33d5a65218734abe78aefcfb3f8f249c",
        ],
    ),
    (
        "com.bawnorton.mixinsquared.adjuster.MixinAnnotationAdjusterRegistrar",
        &[
            "87294ae4ee3cfaf60c66f7a5321ab43831a090a53998413fb8002dba479c07ce",
            "f131b433c131dc2bff244d2a341512028037b7bd7062bb1c935ced992409ac0e",
        ],
    ),
    (
        "com.bawnorton.mixinsquared.adjuster.tools.AdjustableAnnotationNode",
        &[
            "1f3ed1a05177c9934dc0f00298a54034b8dcbde97b6ee8d85d6d9aba273c7cda",
            "7e5848b2c8f48e1a8cb86b8ef6e6fff368e650f670ecd5c9ef578a1e4d4f58ce",
        ],
    ),
    (
        "com.bawnorton.mixinsquared.reflection.TargetClassContextExtension",
        &[
            "cc029285364db56f5f42f230c7fe66f046216bd02caf1e7bbe768beb27e3e39c",
            "d28b682a90aa7e6b6f7fb6c0056f5447bb7732078531fbbec3d57b30e69a1c24",
        ],
    ),
    (
        "com.bawnorton.mixinsquared.reflection.FieldReference",
        &[
            "86dbb0ff2296a604a359f2bc5f8ae59efbe17a736057aebcfe447fa15208c5a8",
            "979102f80c10cbe41e74abeee7554bdec78cd330c98ef4c502fc5e5fa46765de",
        ],
    ),
    (
        "com.bawnorton.mixinsquared.reflection.MixinInfoExtension",
        &[
            "e434fe57498e7e7d0efc0569429c02a08794a43722dc5aaf03fcf1c854df72df",
            "d08e72ed9a968427b38ae699afcf43dc8b97a71ed88e230d3e1f7ebe013f92dc",
        ],
    ),
    (
        "com.bawnorton.mixinsquared.reflection.StateExtension",
        &[
            "0b84908c927ba525aae0b3273a6b267b87e2d0fb3ce5c25c9391ddd3d4ac4ab1",
            "7c9e4493c1e4db99b51839b2fbc68e45280acf0ef9aff85edea9a1e27e598c81",
        ],
    ),
    (
        MIXIN_CONSTRAINTS,
        &["f6925db577d8cd0d4eca34818cf27e57c483fd94221b7e9270ac2a9f329c2821"],
    ),
    (
        "com.moulberry.mixinconstraints.util.MixinHacks",
        &["15cab292f8de687d4297462b7150ae9cfabe526afcffbede8729f224b959ca96"],
    ),
    (
        "me.lucko.spark.fabric.plugin.FabricSparkMixinPlugin",
        &["5e68abfbff941dc2b1533cc077805b8855b8fa40d953346022b7f66625327990"],
    ),
    (
        "fudge.notenoughcrashes.stacktrace.SourceMapPlugin$Capture",
        &["690f2b2de391ca2064530c907179523fd474162823b901b7c3a2dab39f13270d"],
    ),
    (
        "xaeroplus.util.compat.GuiMapAsmWorkaroundMixinPlugin$ComputeLimitsExtension",
        &["b44a50c16b4ded16c514396914693424153d5bdde73a43246e967a0287251c5f"],
    ),
    (
        "com.ishland.c2me.fixes.worldgen.threading_issues.MixinPlugin$1",
        &["4b475ce619534a6640656ab840f7a7922c769d10d0b71e88ab0fe464028a4945"],
    ),
];

/// Audited MixinSquared cancellers (Do a Barrel Roll only cancels `KeyMappingMixin`, never any
/// `BlockEntityType` or `EntityType$Builder` mixin).
const AUDITED_CANCELLERS: &[(&str, &str)] = &[(
    "nl.enjarai.doabarrelroll.DABRMixinCanceller",
    "145c9a26e03c91d269cb292ea2a1630bd6ca749b4a9f1f1ca604d875af458947",
)];

/// Mixin error handlers accepted beside a [`VotePair`], each with the classes that decide its answer.
/// A handler can turn a failure of one Mixin into a warning, and the other still applies. Debugify's
/// answers with the action it was given, except for a Mixin with its own `@BugFix` annotation.
const AUDITED_ERROR_HANDLERS: &[(&str, &[(&str, &str)])] = &[(
    "dev.isxander.debugify.error.DebugifyErrorHandler",
    &[
        (
            "dev.isxander.debugify.error.DebugifyErrorHandler",
            "20abe10b4b35c996a703c6d6e6d548f079be3449dd7351b46cfe71be74e3f2b1",
        ),
        (
            "dev.isxander.debugify.mixinplugin.BugFixDataCache",
            "6bde2932d332bd44bd1c8135de03acd1301b3845f87f6a7cc1c36574020df269",
        ),
        (
            "dev.isxander.debugify.mixinplugin.BugFixDataCache$ResolvedBugFixData",
            "9060dae0218abf28b6534de78ee101bc74731317ec2718aed657f373360b2e58",
        ),
    ],
)];

/// Standard JDK collection classes safe to iterate without executing arbitrary mod code.
const SAFE_JDK_COLLECTIONS: &[&str] = &[
    "java.util.HashSet",
    "java.util.LinkedHashSet",
    "java.util.ArrayList",
    "java.util.Arrays$ArrayList",
    "java.util.ImmutableCollections$ListN",
    "java.util.ImmutableCollections$List12",
    "java.util.ImmutableCollections$SetN",
    "java.util.ImmutableCollections$Set12",
    "java.util.Collections$EmptyList",
    "java.util.Collections$EmptySet",
    "java.util.Collections$SingletonList",
    "java.util.Collections$SingletonSet",
];

/// `factory`, `validBlocks`, and that set's elements.
type ConstructorOperands<'l> = (JObject<'l>, JObject<'l>, Vec<JObject<'l>>);

type DigestCache = Mutex<HashMap<(u64, String), Option<String>>>;

fn digest_cache() -> &'static DigestCache {
    static CACHE: OnceLock<DigestCache> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(super) fn clear_pending_exception(env: &mut JNIEnv) {
    if env.exception_check().unwrap_or(false) {
        let _ = env.exception_clear();
    }
}

/// Class tweakers can change initialization without adding Mixin rows.
/// Also check live Java uncertainty before relying on the installed selection.
pub(super) fn owner_known(env: &mut JNIEnv, owner: &str) -> bool {
    entrypoints_say(env, "entityOwnerKnown", owner)
}

/// Whether every Mixin that may be on `owner` is known, even if a plugin's vote on one is not. No
/// class tweak adds an interface or a constant to it.
fn owner_bounded(env: &mut JNIEnv, owner: &str) -> bool {
    entrypoints_say(env, "entityOwnerBounded", owner)
}

/// As [`owner_bounded`] when class tweaks add exactly `interface` to `owner`, and nothing else.
fn owner_injected(env: &mut JNIEnv, owner: &str, interface: &str) -> bool {
    entrypoints_say(env, "entityOwnerInjected", &format!("{owner}#{interface}"))
}

/// Ask one of `Entrypoints`' yes or no questions about a class. An exception answers no.
pub(super) fn entrypoints_say(env: &mut JNIEnv, question: &str, class: &str) -> bool {
    let mut check = || -> jni::errors::Result<bool> {
        let name = env.new_string(class)?;
        env.call_static_method(
            "decaf/rt/fabric/Entrypoints",
            question,
            "(Ljava/lang/String;)Z",
            &[JValue::Object(&name)],
        )?
        .z()
    };
    check().unwrap_or_else(|_| {
        clear_pending_exception(env);
        false
    })
}

/// Compute and cache (per session) the SHA-256 hex digest of a `.class` resource loaded from
/// `decaf.rt.Driver.loader` without running any mod code.
fn loader_resource_sha256(env: &mut JNIEnv, session: u64, dotted_class: &str) -> Option<String> {
    loader_file_sha256(
        env,
        session,
        format!("{}.class", dotted_class.replace('.', "/")),
    )
}

/// As above for any file, by its path in the jar.
fn loader_file_sha256(env: &mut JNIEnv, session: u64, resource: String) -> Option<String> {
    {
        let cache = digest_cache().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(hit) = cache.get(&(session, resource.clone())) {
            return hit.clone();
        }
    }
    let digest = read_loader_resource_sha256(env, &resource);
    let mut cache = digest_cache().lock().unwrap_or_else(|e| e.into_inner());
    // Bound cache size across long test suites with many sessions.
    if cache.len() > 256 {
        cache.retain(|(s, _), _| *s == session);
    }
    cache.insert((session, resource), digest.clone());
    digest
}

/// Whether no jar of the launch has `resource`. A failed search answers no.
fn loader_file_absent(env: &mut JNIEnv, session: u64, resource: &str) -> bool {
    // A jar path cannot start with a slash, so this is no other entry's key.
    let key = (session, format!("/absent/{resource}"));
    {
        let cache = digest_cache().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(hit) = cache.get(&key) {
            return hit.is_some();
        }
    }
    let mut search = || -> jni::errors::Result<bool> {
        let loader = env
            .get_static_field("decaf/rt/Driver", "loader", "Ldecaf/rt/ModClassLoader;")?
            .l()?;
        if loader.is_null() {
            return Ok(false);
        }
        let name = env.new_string(resource)?;
        let url = env
            .call_method(
                &loader,
                "findResource",
                "(Ljava/lang/String;)Ljava/net/URL;",
                &[JValue::Object(&name)],
            )?
            .l()?;
        Ok(url.is_null())
    };
    let absent = search().unwrap_or_else(|_| {
        clear_pending_exception(env);
        false
    });
    let mut cache = digest_cache().lock().unwrap_or_else(|e| e.into_inner());
    cache.insert(key, absent.then(String::new));
    absent
}

fn read_loader_resource_sha256(env: &mut JNIEnv, resource: &str) -> Option<String> {
    let loader = match env
        .get_static_field("decaf/rt/Driver", "loader", "Ldecaf/rt/ModClassLoader;")
        .and_then(|v| v.l())
    {
        Ok(l) if !l.is_null() => l,
        _ => {
            clear_pending_exception(env);
            return None;
        }
    };
    let name = env.new_string(resource).ok()?;
    let url = match env
        .call_method(
            &loader,
            "findResource",
            "(Ljava/lang/String;)Ljava/net/URL;",
            &[JValue::Object(&name)],
        )
        .and_then(|v| v.l())
    {
        Ok(u) if !u.is_null() => u,
        _ => {
            clear_pending_exception(env);
            return None;
        }
    };
    let stream = match env
        .call_method(
            &loader,
            "openResource",
            "(Ljava/net/URL;)Ljava/io/InputStream;",
            &[JValue::Object(&url)],
        )
        .and_then(|v| v.l())
    {
        Ok(s) if !s.is_null() => s,
        _ => {
            clear_pending_exception(env);
            return None;
        }
    };
    let bytes_obj = env
        .call_method(&stream, "readAllBytes", "()[B", &[])
        .and_then(|v| v.l());
    let _ = env.call_method(&stream, "close", "()V", &[]);
    clear_pending_exception(env);
    let bytes_obj = bytes_obj.ok()?;
    if bytes_obj.is_null() {
        return None;
    }
    let bytes = env.convert_byte_array(JByteArray::from(bytes_obj)).ok()?;
    Some(format!("{:x}", Sha256::digest(&bytes)))
}

fn jni_string(env: &mut JNIEnv, obj: &JObject) -> Option<String> {
    if obj.is_null() {
        return None;
    }
    let jstr = JString::from(env.new_local_ref(obj).ok()?);
    let s = env.get_string(&jstr).ok()?;
    Some(s.into())
}

fn jni_collection_to_vec<'l>(env: &mut JNIEnv<'l>, coll: &JObject) -> Option<Vec<JObject<'l>>> {
    if coll.is_null() {
        return None;
    }
    let arr_obj = match env.call_method(coll, "toArray", "()[Ljava/lang/Object;", &[]) {
        Ok(v) => match v.l() {
            Ok(o) if !o.is_null() => o,
            _ => {
                clear_pending_exception(env);
                return None;
            }
        },
        Err(_) => {
            clear_pending_exception(env);
            return None;
        }
    };
    let arr = JObjectArray::from(arr_obj);
    let len = env.get_array_length(&arr).ok()?;
    let mut out = Vec::with_capacity(len as usize);
    for i in 0..len {
        out.push(env.get_object_array_element(&arr, i).ok()?);
    }
    Some(out)
}

struct MixinAuditEntry {
    mixin_dotted: String,
    possible_targets: Vec<String>,
    declaring_configs: Vec<DeclaringConfigAudit>,
    actual_sha256: Option<String>,
}

struct DeclaringConfigAudit {
    refmap_is_default: bool,
    plugin: Option<PluginAudit>,
}

struct PluginAudit {
    class_name: String,
    loader_matches: bool,
    actual_sha256: Option<String>,
}

struct ExtensionAudit {
    class_name: String,
    loader_matches: bool,
    actual_sha256: Option<String>,
    helper_shas: Vec<(String, Option<String>)>,
    cancellers: Vec<CancellerAudit>,
    adjusters_empty: bool,
    constraints_package: Option<String>,
}

struct CancellerAudit {
    class_name: String,
    loader_matches: bool,
    actual_sha256: Option<String>,
}

struct MixinAuditSnapshot {
    membership_mismatch: bool,
    unvisited_count: i32,
    reselected: bool,
    weaver_started: bool,
    weaver_failure_is_null: bool,
    configs_incomplete: bool,
    entries: Vec<MixinAuditEntry>,
    extensions: Vec<ExtensionAudit>,
}

fn extension_pin_matches(dotted_class: &str, actual: Option<&str>) -> bool {
    let Some(actual) = actual else {
        return false;
    };
    AUDITED_EXTENSION_PINS
        .iter()
        .find(|&&(cls, _)| cls == dotted_class)
        .is_some_and(|&(_, digests)| digests.contains(&actual))
}

/// Pure P1-1 decision gate over a complete [`MixinAuditSnapshot`]:
/// verifies completeness, zero unvisited configs, full refmap target resolution, default refmap on
/// declaring configs, non-empty declaring configs (no dynamic `getMixins()`), pinned mixin and
/// filter-only `IMixinConfigPlugin` SHA-256 digests, pinned live non-builtin `IExtension`s
/// (MixinSquared cancellers/adjusters, non-overlapping `mixinconstraints`), and self-targeting.
#[cfg(test)]
fn verify_mixin_audit_snapshot(
    snap: &MixinAuditSnapshot,
    target_internal: &str,
    allowed_mixins: &[(&str, &str)],
    allowed_plugins: &[(&str, &str)],
) -> bool {
    verify_live_snapshot(
        snap,
        target_internal,
        allowed_mixins,
        allowed_plugins,
        |_| true,
    )
}

fn verify_live_snapshot(
    snap: &MixinAuditSnapshot,
    target_internal: &str,
    allowed_mixins: &[(&str, &str)],
    allowed_plugins: &[(&str, &str)],
    mut untouched: impl FnMut(&str) -> bool,
) -> bool {
    if snap.membership_mismatch
        || snap.unvisited_count != 0
        || snap.reselected
        || !snap.weaver_started
        || !snap.weaver_failure_is_null
        || snap.configs_incomplete
        || snap.entries.is_empty()
    {
        return false;
    }

    let target_dotted = target_internal.replace('/', ".");
    let mut matched = 0usize;
    let mut all_plan_targets = std::collections::HashSet::new();
    let mut checked_classes = std::collections::HashSet::new();

    for entry in &snap.entries {
        if entry.possible_targets.is_empty() {
            return false;
        }
        let mut targets_ours = false;
        for t in &entry.possible_targets {
            if t == "?" || t.is_empty() {
                return false;
            }
            let t_dotted = t.replace('/', ".");
            if t == target_internal || t_dotted == target_dotted {
                targets_ours = true;
            }
            all_plan_targets.insert(t_dotted);
        }
        if !targets_ours {
            continue;
        }
        matched += 1;
        let Some(&(_, expected_sha)) = allowed_mixins
            .iter()
            .find(|&&(cls, _)| cls == entry.mixin_dotted)
        else {
            return false;
        };
        if entry.actual_sha256.as_deref() != Some(expected_sha) {
            return false;
        }
        checked_classes.insert(entry.mixin_dotted.clone());

        if entry.declaring_configs.is_empty() {
            return false;
        }
        for cfg in &entry.declaring_configs {
            if !cfg.refmap_is_default {
                return false;
            }
            if let Some(plugin) = &cfg.plugin {
                if !plugin.loader_matches {
                    return false;
                }
                let Some(&(_, expected_plugin_sha)) = allowed_plugins
                    .iter()
                    .find(|&&(cls, _)| cls == plugin.class_name)
                else {
                    return false;
                };
                if plugin.actual_sha256.as_deref() != Some(expected_plugin_sha) {
                    return false;
                }
                checked_classes.insert(plugin.class_name.clone());
            }
        }
    }

    if matched == 0 {
        return false;
    }

    if !verify_extensions(
        &snap.extensions,
        |package| allowed_mixins.iter().any(|(m, _)| m.starts_with(package)),
        &mut checked_classes,
    ) {
        return false;
    }

    !checked_classes
        .iter()
        .any(|c| all_plan_targets.contains(c) || !untouched(c))
}

/// Whether every live extension is audited and changes none of the mixins the caller relies on:
/// `mixin_in` tells whether a package prefix holds one. Adds the classes whose bytes that rests
/// on to `checked_classes`; the caller checks that nothing edits them.
fn verify_extensions(
    extensions: &[ExtensionAudit],
    mixin_in: impl Fn(&str) -> bool,
    checked_classes: &mut std::collections::HashSet<String>,
) -> bool {
    for ext in extensions {
        if !ext.loader_matches {
            return false;
        }
        let Some(&(_, helpers)) = AUDITED_EXTENSIONS
            .iter()
            .find(|&&(name, _)| name == ext.class_name)
        else {
            return false;
        };
        if !extension_pin_matches(&ext.class_name, ext.actual_sha256.as_deref()) {
            return false;
        }
        checked_classes.insert(ext.class_name.clone());
        for &helper in helpers {
            let helper_sha = ext
                .helper_shas
                .iter()
                .find(|(name, _)| name == helper)
                .and_then(|(_, sha)| sha.as_deref());
            if !extension_pin_matches(helper, helper_sha) {
                return false;
            }
            checked_classes.insert(helper.to_owned());
        }
        if ext.class_name == SQUARED_CANCEL {
            for canceller in &ext.cancellers {
                if !canceller.loader_matches {
                    return false;
                }
                let Some(&(_, expected_sha)) = AUDITED_CANCELLERS
                    .iter()
                    .find(|&&(name, _)| name == canceller.class_name)
                else {
                    return false;
                };
                if canceller.actual_sha256.as_deref() != Some(expected_sha) {
                    return false;
                }
                checked_classes.insert(canceller.class_name.clone());
            }
        } else if ext.class_name == SQUARED_ADJUST {
            if !ext.adjusters_empty {
                return false;
            }
        } else if ext.class_name == MIXIN_CONSTRAINTS {
            let Some(pkg) = ext.constraints_package.as_deref() else {
                return false;
            };
            if pkg.is_empty() || mixin_in(pkg) {
                return false;
            }
        }
    }
    true
}

/// Whether no live Mixin extension changes how `mixins` (binary names) apply, by the same audit
/// as [`verify_audited_target_mixins`]'s.
pub(super) fn extensions_spare(env: &mut JNIEnv, session: u64, mixins: &[String]) -> bool {
    let service_loader = match env
        .get_static_field(
            "decaf/rt/mixin/impl/Service",
            "loader",
            "Ljava/net/URLClassLoader;",
        )
        .and_then(|v| v.l())
    {
        Ok(l) if !l.is_null() => l,
        _ => {
            clear_pending_exception(env);
            return false;
        }
    };
    let Some(extensions) = collect_live_extensions(env, session, &service_loader) else {
        clear_pending_exception(env);
        return false;
    };
    let mut checked = std::collections::HashSet::new();
    if !verify_extensions(
        &extensions,
        |package| mixins.iter().any(|m| m.starts_with(package)),
        &mut checked,
    ) {
        return false;
    }
    if checked.is_empty() {
        return true;
    }
    let names = checked.into_iter().collect::<Vec<_>>().join(",");
    let mut untouched = || -> jni::errors::Result<bool> {
        let names = env.new_string(&names)?;
        env.call_static_method(
            "decaf/rt/fabric/Entrypoints",
            "launchMainUntouched",
            "(Ljava/lang/String;)Z",
            &[JValue::Object(&names)],
        )?
        .z()
    };
    untouched().unwrap_or_else(|_| {
        clear_pending_exception(env);
        false
    })
}

/// Load the registrars that [`collect_live_extensions`] reads, while no bridge state is borrowed.
///
/// MixinSquared loads one only when a mod registers with it, or when a Mixin is first applied. The
/// mod loader's own natives need the state, so a first load by an audit that runs with it borrowed
/// is refused as a reentrant call, and that audit fails. This proves nothing: only a registrar
/// with audited bytes, whose initializer makes a set and a logger, is loaded, and the audit still
/// reads and checks everything itself.
pub(super) fn load_extension_registrars(env: &mut JNIEnv, session: u64) {
    let live = env
        .call_static_method(
            "decaf/rt/mixin/impl/MixinWeaver",
            "liveExtensions",
            "()Ljava/util/List;",
            &[],
        )
        .and_then(|v| v.l());
    let Ok(live) = live else {
        clear_pending_exception(env);
        return;
    };
    let extensions = jni_collection_to_vec(env, &live).unwrap_or_default();
    for ext in extensions.iter().filter(|ext| !ext.is_null()) {
        let name = env
            .get_object_class(ext)
            .and_then(|class| env.call_method(&class, "getName", "()Ljava/lang/String;", &[]))
            .and_then(|v| v.l());
        let Ok(name) = name else {
            clear_pending_exception(env);
            continue;
        };
        let name = jni_string(env, &name);
        let Some(&(_, registrar, field)) = EXTENSION_REGISTRARS
            .iter()
            .find(|(extension, ..)| name.as_deref() == Some(*extension))
        else {
            continue;
        };
        let found = loader_resource_sha256(env, session, registrar);
        if extension_pin_matches(registrar, found.as_deref()) {
            let _ = read_static_registrar_collection(env, registrar, field);
        }
    }
    clear_pending_exception(env);
}

// Use Java-side reflection. AccessibleObject.setAccessible
// is caller-sensitive and a JNI caller has no Java frame.
fn read_static_registrar_collection<'l>(
    env: &mut JNIEnv<'l>,
    registrar_dotted: &str,
    field_name: &str,
) -> Option<Vec<JObject<'l>>> {
    let registrar = env.new_string(registrar_dotted).ok()?;
    let field = env.new_string(field_name).ok()?;
    let coll = env
        .call_static_method(
            "decaf/rt/mixin/impl/MixinWeaver",
            "registered",
            "(Ljava/lang/String;Ljava/lang/String;)Ljava/util/Collection;",
            &[JValue::Object(&registrar), JValue::Object(&field)],
        )
        .and_then(|v| v.l())
        .map_err(|_| clear_pending_exception(env))
        .ok()?;
    jni_collection_to_vec(env, &coll)
}

fn collect_live_extensions(
    env: &mut JNIEnv,
    session: u64,
    service_loader: &JObject,
) -> Option<Vec<ExtensionAudit>> {
    let live_obj = match env
        .call_static_method(
            "decaf/rt/mixin/impl/MixinWeaver",
            "liveExtensions",
            "()Ljava/util/List;",
            &[],
        )
        .and_then(|v| v.l())
    {
        Ok(list) if !list.is_null() => list,
        _ => {
            clear_pending_exception(env);
            return None;
        }
    };
    let extensions = jni_collection_to_vec(env, &live_obj)?;
    let mut out = Vec::with_capacity(extensions.len());
    for ext in &extensions {
        if ext.is_null() {
            return None;
        }
        let Ok(cls) = env.get_object_class(ext) else {
            clear_pending_exception(env);
            return None;
        };
        let Ok(ext_loader) = env
            .call_method(&cls, "getClassLoader", "()Ljava/lang/ClassLoader;", &[])
            .and_then(|v| v.l())
        else {
            clear_pending_exception(env);
            return None;
        };
        let loader_matches = env
            .is_same_object(&ext_loader, service_loader)
            .unwrap_or(false);
        let Ok(name_obj) = env
            .call_method(&cls, "getName", "()Ljava/lang/String;", &[])
            .and_then(|v| v.l())
        else {
            clear_pending_exception(env);
            return None;
        };
        let ext_name = jni_string(env, &name_obj)?;
        let actual_sha256 = loader_resource_sha256(env, session, &ext_name);
        let mut helper_shas = Vec::new();
        if let Some(&(_, helpers)) = AUDITED_EXTENSIONS
            .iter()
            .find(|&&(name, _)| name == ext_name)
        {
            for &helper in helpers {
                helper_shas.push((
                    helper.to_owned(),
                    loader_resource_sha256(env, session, helper),
                ));
            }
        }
        let mut cancellers = Vec::new();
        let mut adjusters_empty = true;
        let mut constraints_package = None;
        if ext_name == SQUARED_CANCEL {
            let list = read_static_registrar_collection(
                env,
                "com.bawnorton.mixinsquared.canceller.MixinCancellerRegistrar",
                "cancellers",
            )?;
            for canceller in &list {
                if canceller.is_null() {
                    return None;
                }
                let Ok(c_cls) = env.get_object_class(canceller) else {
                    clear_pending_exception(env);
                    return None;
                };
                let Ok(c_loader) = env
                    .call_method(&c_cls, "getClassLoader", "()Ljava/lang/ClassLoader;", &[])
                    .and_then(|v| v.l())
                else {
                    clear_pending_exception(env);
                    return None;
                };
                let c_loader_matches = env
                    .is_same_object(&c_loader, service_loader)
                    .unwrap_or(false);
                let Ok(c_name_obj) = env
                    .call_method(&c_cls, "getName", "()Ljava/lang/String;", &[])
                    .and_then(|v| v.l())
                else {
                    clear_pending_exception(env);
                    return None;
                };
                let c_name = jni_string(env, &c_name_obj)?;
                let c_sha = loader_resource_sha256(env, session, &c_name);
                cancellers.push(CancellerAudit {
                    class_name: c_name,
                    loader_matches: c_loader_matches,
                    actual_sha256: c_sha,
                });
            }
        } else if ext_name == SQUARED_ADJUST {
            let list = read_static_registrar_collection(
                env,
                "com.bawnorton.mixinsquared.adjuster.MixinAnnotationAdjusterRegistrar",
                "adjusters",
            )?;
            adjusters_empty = list.is_empty();
        } else if ext_name == MIXIN_CONSTRAINTS {
            let pkg_obj = match env
                .get_field(ext, "mixinPackage", "Ljava/lang/String;")
                .and_then(|v| v.l())
            {
                Ok(p) if !p.is_null() => p,
                _ => {
                    clear_pending_exception(env);
                    return None;
                }
            };
            constraints_package = jni_string(env, &pkg_obj);
        }
        out.push(ExtensionAudit {
            class_name: ext_name,
            loader_matches,
            actual_sha256,
            helper_shas,
            cancellers,
            adjusters_empty,
            constraints_package,
        });
    }
    Some(out)
}

/// What an audit asks of the plugins' votes on its target.
#[derive(Clone, Copy)]
enum Votes<'a> {
    /// Each allowed Mixin is surely selected.
    Settled,
    /// The effects are safe with and without each allowed Mixin, so only the list has to be
    /// complete. A Mixin in `refmaps` belongs to configs that map names with exactly that file,
    /// `(mixin, (file, SHA-256))`. Class tweaks may add the interface `injected` to the target,
    /// if it is that file.
    Open {
        refmaps: &'a [(String, (&'a str, &'a str))],
        injected: Option<(&'a str, &'a str)>,
    },
}

/// One class to audit. Names of Mixins and plugins are dotted, those of classes internal.
struct Audit<'a> {
    target: &'a str,
    /// The only Mixins it may have, and the only plugins their configs may have, by SHA-256.
    mixins: &'a [(&'a str, &'a str)],
    plugins: &'a [(&'a str, &'a str)],
    /// Classes no Mixin of the launch may target.
    dependencies: &'a [&'a str],
    votes: Votes<'a>,
}

/// Collect live JNI Mixin weaver/config/refmap/plugin/extension state and run
/// [`verify_mixin_audit_snapshot`] (P1-1).
fn verify_audited_target_mixins(
    host: &horizon_native_java::StdHost,
    env: &mut JNIEnv,
    session: u64,
    audit: &Audit,
) -> bool {
    let &Audit {
        target: target_internal,
        mixins: allowed_mixins,
        plugins: allowed_plugins,
        dependencies,
        votes,
    } = audit;
    let (mut expected, known): (std::collections::HashSet<String>, bool) = match votes {
        Votes::Settled => {
            let Some(selected) = host.entity_mixins(target_internal) else {
                return false;
            };
            let names = selected
                .iter()
                .map(|edit| edit.summary.mixin.replace('/', "."));
            (names.collect(), owner_known(env, target_internal))
        }
        // The caller's proof has one entry for every Mixin the host knows of.
        Votes::Open { injected, .. } => (
            allowed_mixins
                .iter()
                .map(|(mixin, _)| (*mixin).to_owned())
                .collect(),
            owner_bounded(env, target_internal)
                || injected.is_some_and(|(interface, sha256)| {
                    owner_injected(env, target_internal, interface)
                        && loader_file_sha256(env, session, format!("{interface}.class")).as_deref()
                            == Some(sha256)
                }),
        ),
    };
    if expected.is_empty() || !known || !selection_complete(env) {
        return false;
    }

    let unvisited_count = match env
        .call_static_method(
            "org/spongepowered/asm/mixin/Mixins",
            "getUnvisitedCount",
            "()I",
            &[],
        )
        .and_then(|v| v.i())
    {
        Ok(n) => n,
        Err(_) => {
            clear_pending_exception(env);
            return false;
        }
    };

    let loader = match env
        .get_static_field("decaf/rt/Driver", "loader", "Ldecaf/rt/ModClassLoader;")
        .and_then(|v| v.l())
    {
        Ok(l) if !l.is_null() => l,
        _ => {
            clear_pending_exception(env);
            return false;
        }
    };
    let is_fabric = env
        .is_instance_of(&loader, "decaf/rt/fabric/FabricClassLoader")
        .unwrap_or_else(|_| {
            clear_pending_exception(env);
            false
        });
    if !is_fabric {
        return false;
    }
    let reselected = match env
        .get_field(&loader, "reselected", "Z")
        .and_then(|v| v.z())
    {
        Ok(r) => r,
        Err(_) => {
            clear_pending_exception(env);
            return false;
        }
    };
    let weaver = match env
        .get_field(&loader, "weaving", "Ldecaf/rt/mixin/Weaving;")
        .and_then(|v| v.l())
    {
        Ok(w) if !w.is_null() => w,
        _ => {
            clear_pending_exception(env);
            return false;
        }
    };
    let is_mixin_weaver = env
        .is_instance_of(&weaver, "decaf/rt/mixin/impl/MixinWeaver")
        .unwrap_or_else(|_| {
            clear_pending_exception(env);
            false
        });
    if !is_mixin_weaver {
        return false;
    }
    let weaver_started = env
        .get_field(&weaver, "started", "Z")
        .and_then(|v| v.z())
        .unwrap_or_else(|_| {
            clear_pending_exception(env);
            false
        });
    let weaver_failure_is_null = env
        .get_field(&weaver, "failure", "Ljava/lang/String;")
        .and_then(|v| v.l())
        .map(|o| o.is_null())
        .unwrap_or_else(|_| {
            clear_pending_exception(env);
            false
        });
    // A counted plugin decision cannot prove a Mixin was selected. The union below
    // includes even filtered declarations, and the accepted effects must be safe whether
    // each applies or not. Never use this proof to enable a Mixin-only method.
    let service_loader = match env
        .get_static_field(
            "decaf/rt/mixin/impl/Service",
            "loader",
            "Ljava/net/URLClassLoader;",
        )
        .and_then(|v| v.l())
    {
        Ok(l) if !l.is_null() => l,
        _ => {
            clear_pending_exception(env);
            return false;
        }
    };

    let configs = match env
        .get_field(&weaver, "configs", "Ldecaf/rt/mixin/impl/Configs;")
        .and_then(|v| v.l())
    {
        Ok(c) if !c.is_null() => c,
        _ => {
            clear_pending_exception(env);
            return false;
        }
    };
    let configs_incomplete = env
        .get_field(&configs, "incomplete", "Z")
        .and_then(|v| v.z())
        .unwrap_or_else(|_| {
            clear_pending_exception(env);
            true
        });

    let selected_list = match env
        .call_method(&weaver, "selectedConfigs", "()Ljava/util/List;", &[])
        .and_then(|v| v.l())
    {
        Ok(l) if !l.is_null() => l,
        _ => {
            clear_pending_exception(env);
            return false;
        }
    };
    let mappers = match env
        .call_static_method(
            "decaf/rt/mixin/impl/Configs",
            "mappers",
            "(Ljava/util/Collection;)Ljava/util/Map;",
            &[JValue::Object(&selected_list)],
        )
        .and_then(|v| v.l())
    {
        Ok(m) if !m.is_null() => m,
        _ => {
            clear_pending_exception(env);
            return false;
        }
    };
    let Some(selected_objs) = jni_collection_to_vec(env, &selected_list) else {
        return false;
    };
    let mut selected_by_name = HashMap::with_capacity(selected_objs.len());
    for cfg in selected_objs {
        if cfg.is_null() {
            return false;
        }
        let Ok(name_obj) = env
            .call_method(&cfg, "getName", "()Ljava/lang/String;", &[])
            .and_then(|v| v.l())
        else {
            clear_pending_exception(env);
            return false;
        };
        let Some(name) = jni_string(env, &name_obj) else {
            return false;
        };
        if selected_by_name
            .insert(name.trim_start_matches('/').to_owned(), cfg)
            .is_some()
        {
            return false;
        }
    }

    // One call walks every listed mixin. A JNI walk of the list costs several calls and local
    // references for each mixin of the pack, and one factory needs many audits.
    let Some((mixin_keys, planned)) =
        audit_targets(env, &configs, &mappers, target_internal, dependencies)
    else {
        return false;
    };

    let mut entries = Vec::with_capacity(mixin_keys.len());
    for mixin_obj in &mixin_keys {
        let Some(mixin_raw) = jni_string(env, mixin_obj) else {
            return false;
        };
        let mixin_dotted = mixin_raw.replace('/', ".");
        let mut declaring_configs = Vec::new();
        // Both directions matter: neither raw-only declarations nor an
        // unexamined runtime edit can justify this exception.
        if !expected.remove(&mixin_dotted) {
            return false;
        }
        let actual_sha256 = loader_resource_sha256(env, session, &mixin_dotted);
        let decl_set = match env
            .call_method(
                &configs,
                "declaring",
                "(Ljava/lang/String;)Ljava/util/Set;",
                &[JValue::Object(mixin_obj)],
            )
            .and_then(|v| v.l())
        {
            Ok(s) if !s.is_null() => s,
            _ => {
                clear_pending_exception(env);
                return false;
            }
        };
        let Some(decl_objs) = jni_collection_to_vec(env, &decl_set) else {
            return false;
        };
        for cfg_name_obj in &decl_objs {
            let Some(cfg_name) = jni_string(env, cfg_name_obj) else {
                return false;
            };
            let Some(cfg_obj) = selected_by_name.get(&cfg_name) else {
                return false;
            };
            let refmap = match votes {
                Votes::Open { refmaps, .. } => refmaps
                    .iter()
                    .find(|(mixin, _)| *mixin == mixin_dotted)
                    .map(|&(_, refmap)| refmap),
                Votes::Settled => None,
            };
            let config_known = match refmap {
                None => env
                    .call_method(
                        &weaver,
                        "entityConfigKnown",
                        "(Lorg/spongepowered/asm/mixin/extensibility/IMixinConfig;)Z",
                        &[JValue::Object(cfg_obj)],
                    )
                    .and_then(|v| v.z())
                    .unwrap_or_else(|_| {
                        clear_pending_exception(env);
                        false
                    }),
                Some((file, sha256)) => {
                    config_uses_refmap(env, &weaver, cfg_obj, file)
                        && loader_file_sha256(env, session, file.to_owned()).as_deref()
                            == Some(sha256)
                }
            };
            if !config_known {
                return false;
            }
            let mapper_obj = match env
                .call_method(
                    &mappers,
                    "get",
                    "(Ljava/lang/Object;)Ljava/lang/Object;",
                    &[JValue::Object(cfg_name_obj)],
                )
                .and_then(|v| v.l())
            {
                Ok(m) if !m.is_null() => m,
                _ => {
                    clear_pending_exception(env);
                    return false;
                }
            };
            // A pinned refmap is as good as none: the proof has read what it maps.
            let refmap_is_default = refmap.is_some()
                || env
                    .call_method(&mapper_obj, "isDefault", "()Z", &[])
                    .and_then(|v| v.z())
                    .unwrap_or_else(|_| {
                        clear_pending_exception(env);
                        false
                    });
            let plugin_obj = match env
                .call_method(
                    cfg_obj,
                    "getPlugin",
                    "()Lorg/spongepowered/asm/mixin/extensibility/IMixinConfigPlugin;",
                    &[],
                )
                .and_then(|v| v.l())
            {
                Ok(p) => p,
                Err(_) => {
                    clear_pending_exception(env);
                    return false;
                }
            };
            let plugin = if plugin_obj.is_null() {
                None
            } else {
                let Ok(p_cls) = env.get_object_class(&plugin_obj) else {
                    clear_pending_exception(env);
                    return false;
                };
                let Ok(p_loader) = env
                    .call_method(&p_cls, "getClassLoader", "()Ljava/lang/ClassLoader;", &[])
                    .and_then(|v| v.l())
                else {
                    clear_pending_exception(env);
                    return false;
                };
                let loader_matches = env
                    .is_same_object(&p_loader, &service_loader)
                    .unwrap_or(false);
                let Ok(p_name_obj) = env
                    .call_method(&p_cls, "getName", "()Ljava/lang/String;", &[])
                    .and_then(|v| v.l())
                else {
                    clear_pending_exception(env);
                    return false;
                };
                let Some(p_name) = jni_string(env, &p_name_obj) else {
                    return false;
                };
                let actual_plugin_sha = loader_resource_sha256(env, session, &p_name);
                Some(PluginAudit {
                    class_name: p_name,
                    loader_matches,
                    actual_sha256: actual_plugin_sha,
                })
            };
            declaring_configs.push(DeclaringConfigAudit {
                refmap_is_default,
                plugin,
            });
        }
        entries.push(MixinAuditEntry {
            mixin_dotted,
            possible_targets: vec![target_internal.to_owned()],
            declaring_configs,
            actual_sha256,
        });
    }

    let Some(extensions) = collect_live_extensions(env, session, &service_loader) else {
        return false;
    };

    let snapshot = MixinAuditSnapshot {
        membership_mismatch: !expected.is_empty(),
        unvisited_count,
        reselected,
        weaver_started,
        weaver_failure_is_null,
        configs_incomplete,
        entries,
        extensions,
    };
    // Raw helper hashes do not cover edits to the helper itself. Also
    // consult remapped, early and uncertain targets in the shared selection.
    verify_live_snapshot(
        &snapshot,
        target_internal,
        allowed_mixins,
        allowed_plugins,
        |name| {
            // The entries only have the target. `planned` has what every other mixin may target.
            let owner = name.replace('.', "/");
            !audit_plans(env, &planned, name)
                && !host.entity_owner_hooked(&owner)
                && owner_known(env, &owner)
        },
    )
}

/// `Configs.auditTargets`: the mixins that may target `target`, in listing order, and the set of
/// binary names that any listed mixin may target. It reads the live lists on every call. `None`
/// when a mixin's targets are not known, or when one may target a class in `dependencies`.
fn audit_targets<'l>(
    env: &mut JNIEnv<'l>,
    configs: &JObject,
    mappers: &JObject,
    target: &str,
    dependencies: &[&str],
) -> Option<(Vec<JObject<'l>>, JObject<'l>)> {
    let mut walk = || -> jni::errors::Result<Option<(JObject<'l>, JObject<'l>)>> {
        let target = env.new_string(target)?;
        // No class name has a semicolon.
        let dependencies = env.new_string(dependencies.join(";"))?;
        let found = env
            .call_method(
                configs,
                "auditTargets",
                "(Ljava/lang/String;Ljava/lang/String;Ljava/util/Map;)[Ljava/util/Collection;",
                &[
                    JValue::Object(&target),
                    JValue::Object(&dependencies),
                    JValue::Object(mappers),
                ],
            )?
            .l()?;
        if found.is_null() {
            return Ok(None);
        }
        let found = JObjectArray::from(found);
        Ok(Some((
            env.get_object_array_element(&found, 0)?,
            env.get_object_array_element(&found, 1)?,
        )))
    };
    let (mixins, planned) = walk().unwrap_or_else(|_| {
        clear_pending_exception(env);
        None
    })?;
    Some((jni_collection_to_vec(env, &mixins)?, planned))
}

/// Whether the set of [`audit_targets`] has `name`. A failed query answers yes, which refuses.
fn audit_plans(env: &mut JNIEnv, planned: &JObject, name: &str) -> bool {
    let mut query = || -> jni::errors::Result<bool> {
        let name = env.new_string(name)?;
        env.call_method(
            planned,
            "contains",
            "(Ljava/lang/Object;)Z",
            &[JValue::Object(&name)],
        )?
        .z()
    };
    query().unwrap_or_else(|_| {
        clear_pending_exception(env);
        true
    })
}

/// Whether `config` maps names with the refmap `file`, read without a wrapper.
fn config_uses_refmap(env: &mut JNIEnv, weaver: &JObject, config: &JObject, file: &str) -> bool {
    let mut check = || -> jni::errors::Result<bool> {
        let name = env.new_string(file)?;
        env.call_method(
            weaver,
            "entityConfigMaps",
            "(Lorg/spongepowered/asm/mixin/extensibility/IMixinConfig;Ljava/lang/String;)Z",
            &[JValue::Object(config), JValue::Object(&name)],
        )?
        .z()
    };
    check().unwrap_or_else(|_| {
        clear_pending_exception(env);
        false
    })
}

/// The host checked the votes on the builder and the required cast. The loader must see
/// the same possible product Mixins, plugins and interface bytes, without a refmap.
pub(super) fn verified_entity_type_edit(
    env: &mut JNIEnv,
    session: u64,
    host: &horizon_native_java::StdHost,
    edit: &horizon_native_java::entity_builder::EntityTypeEdit,
) -> bool {
    let names: Vec<_> = edit
        .mixins()
        .map(|(name, digest)| (name.replace('/', "."), digest))
        .collect();
    let mixins: Vec<_> = names
        .iter()
        .map(|(name, digest)| (name.as_str(), *digest))
        .collect();
    let plugins: Vec<_> = edit.plugins().collect();
    let dependencies: Vec<_> = edit.dependencies().collect();
    let audit = Audit {
        target: "net/minecraft/world/entity/EntityType",
        mixins: &mixins,
        plugins: &plugins,
        dependencies: &dependencies,
        votes: Votes::Open {
            refmaps: &[],
            injected: None,
        },
    };
    edit.used().all(|(class, digest)| {
        loader_file_sha256(env, session, format!("{class}.class")).as_deref() == Some(digest)
    }) && verify_audited_target_mixins(host, env, session, &audit)
}

/// Check a proof of `helper_mixins` against the live launch: the mod classes and fields it
/// relies on, then each class it covers.
pub(super) fn verified_helper_edit(
    env: &mut JNIEnv,
    session: u64,
    host: &horizon_native_java::StdHost,
    edit: &horizon_native_java::entity_builder::HelperEdit,
) -> bool {
    let dependencies: Vec<_> = edit.dependencies().collect();
    edit.used().all(|(class, sha256)| {
        loader_file_sha256(env, session, format!("{class}.class")).as_deref() == Some(sha256)
    }) && edit
        .opened()
        .all(|field| entrypoints_say(env, "entityFieldOpened", field))
        && edit.edited().all(|(target, pins)| {
            let names: Vec<_> = pins.iter().map(|pin| pin.mixin.replace('/', ".")).collect();
            let allowed: Vec<_> = names
                .iter()
                .zip(pins)
                .map(|(name, pin)| (name.as_str(), pin.sha256))
                .collect();
            let refmaps: Vec<_> = names
                .iter()
                .zip(pins)
                .filter_map(|(name, pin)| Some((name.clone(), pin.refmap?)))
                .collect();
            let audit = Audit {
                target,
                mixins: &allowed,
                plugins: AUDITED_HELPER_PLUGINS,
                dependencies: &dependencies,
                votes: Votes::Open {
                    refmaps: &refmaps,
                    injected: edit.injected().filter(|_| target == edit.owner()),
                },
            };
            verify_audited_target_mixins(host, env, session, &audit)
        })
}

/// Classes by binary name, each with the hash of the file found for it.
type Hashed = Vec<(String, Option<String>)>;

/// What the live launch says about a [`VotePair`].
struct VoteAudit {
    config_sha256: Option<String>,
    /// No jar has one of [`VotePair::packages`].
    packages_bare: bool,
    /// Mixin read both Mixins from that config alone, and the plugin refuses neither by name.
    one_config: bool,
    /// Every registered error handler, with the hashes found for the classes audited with it.
    handlers: Vec<(String, Hashed)>,
}

/// Whether one vote covers both Mixins of `pair`. [`verified_helper_edit`] has checked the plugin,
/// the classes it asks and the Mixin extensions. `untouched` tells whether nothing edits a class.
fn vote_shared(
    pair: &VotePair,
    audit: &VoteAudit,
    mut untouched: impl FnMut(&str) -> bool,
) -> bool {
    audit.one_config
        && audit.packages_bare
        && audit.config_sha256.as_deref() == Some(pair.config.1)
        && audit.handlers.iter().all(|(handler, found)| {
            AUDITED_ERROR_HANDLERS
                .iter()
                .find(|&&(name, _)| name == handler.as_str())
                .is_some_and(|&(_, pins)| {
                    pins.iter().all(|&(class, sha256)| {
                        found.iter().any(|(name, actual)| {
                            name == class && actual.as_deref() == Some(sha256)
                        }) && untouched(class)
                    })
                })
        })
}

/// Check against the live launch that the plugin answers alike for both Mixins of `pair`. Call it
/// after [`verified_helper_edit`] accepted the proof that has the pair.
pub(super) fn verified_shared_vote(
    env: &mut JNIEnv,
    session: u64,
    host: &horizon_native_java::StdHost,
    pair: &VotePair,
) -> bool {
    let Some(handlers) = live_error_handlers(env, session) else {
        return false;
    };
    let audit = VoteAudit {
        config_sha256: loader_file_sha256(env, session, pair.config.0.to_owned()),
        packages_bare: pair
            .packages
            .iter()
            .all(|file| loader_file_absent(env, session, file)),
        one_config: one_config_votes(env, pair),
        handlers,
    };
    vote_shared(pair, &audit, |class| {
        let owner = class.replace('.', "/");
        !host.entity_owner_hooked(&owner) && owner_known(env, &owner)
    })
}

/// Mixin's error handlers, or `None` when they cannot be read.
fn live_error_handlers(env: &mut JNIEnv, session: u64) -> Option<Vec<(String, Hashed)>> {
    let set = env
        .call_static_method(
            "org/spongepowered/asm/mixin/Mixins",
            "getErrorHandlerClasses",
            "()Ljava/util/Set;",
            &[],
        )
        .and_then(|v| v.l())
        .map_err(|_| clear_pending_exception(env))
        .ok()?;
    let mut out = Vec::new();
    for name in jni_collection_to_vec(env, &set)? {
        let handler = jni_string(env, &name)?;
        let pins = AUDITED_ERROR_HANDLERS
            .iter()
            .find(|&&(name, _)| name == handler)
            .map_or(&[] as &[(&str, &str)], |&(_, pins)| pins);
        let found = pins
            .iter()
            .map(|&(class, _)| {
                (
                    class.to_owned(),
                    loader_resource_sha256(env, session, class),
                )
            })
            .collect();
        out.push((handler, found));
    }
    Some(out)
}

/// `MixinWeaver.entityVoteShared`: how Mixin read the config, and what the plugin refuses by name.
fn one_config_votes(env: &mut JNIEnv, pair: &VotePair) -> bool {
    let mut check = || -> jni::errors::Result<bool> {
        let loader = env
            .get_static_field("decaf/rt/Driver", "loader", "Ldecaf/rt/ModClassLoader;")?
            .l()?;
        if loader.is_null() || !env.is_instance_of(&loader, "decaf/rt/fabric/FabricClassLoader")? {
            return Ok(false);
        }
        let weaver = env
            .get_field(&loader, "weaving", "Ldecaf/rt/mixin/Weaving;")?
            .l()?;
        if weaver.is_null() || !env.is_instance_of(&weaver, "decaf/rt/mixin/impl/MixinWeaver")? {
            return Ok(false);
        }
        let config = env.new_string(pair.config.0)?;
        let first = env.new_string(pair.mixins[0].replace('/', "."))?;
        let second = env.new_string(pair.mixins[1].replace('/', "."))?;
        env.call_method(
            &weaver,
            "entityVoteShared",
            "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)Z",
            &[
                JValue::Object(&config),
                JValue::Object(&first),
                JValue::Object(&second),
            ],
        )?
        .z()
    };
    check().unwrap_or_else(|_| {
        clear_pending_exception(env);
        false
    })
}

/// Verify every effective Mixin against the same live snapshot as the builder.
/// Mixin's own condition for an enum extension is read from its live config.
/// `helpers` are proofs that [`verified_helper_edit`] has checked. A dependency
/// with one may have Mixins.
pub(super) fn verified_category_capacity(
    env: &mut JNIEnv,
    session: u64,
    host: &horizon_native_java::StdHost,
    edit: &horizon_native_java::entity_builder::CategoryCapacityEdit,
    helpers: &[horizon_native_java::entity_builder::HelperEdit],
) -> bool {
    use std::fmt::Write;
    let digests: Vec<_> = edit
        .mixins()
        .map(|(name, digest)| {
            let mut hex = String::with_capacity(64);
            for byte in digest {
                write!(hex, "{byte:02x}").unwrap();
            }
            (name, hex)
        })
        .collect();
    let allowed: Vec<_> = digests
        .iter()
        .map(|(name, hex)| (*name, hex.as_str()))
        .collect();
    let dependencies: Vec<_> = edit
        .initialization_dependencies()
        .filter(|name| !helpers.iter().any(|helper| helper.owner() == *name))
        .collect();
    verify_audited_target_mixins(
        host,
        env,
        session,
        &Audit {
            target: horizon_native_java::entity_builder::MOB_CATEGORY,
            mixins: &allowed,
            plugins: AUDITED_CATEGORY_PLUGINS,
            dependencies: &dependencies,
            votes: Votes::Settled,
        },
    ) && edit
        .enum_extension()
        .is_none_or(|mixin| entrypoints_say(env, "entityEnumExtension", mixin))
}

/// Check whether `EntityType$Builder` is only targeted by the audited Fabric API
/// `EntityTypeBuilderMixin` (`75466f...`), with complete selection, clean refmaps,
/// clean plugins, no unvisited configs, and pinned harmless extensions.
pub(super) fn verified_entity_builder_mixins(
    env: &mut JNIEnv,
    session: u64,
    host: &horizon_native_java::StdHost,
) -> bool {
    verify_audited_target_mixins(
        host,
        env,
        session,
        &Audit {
            target: "net/minecraft/world/entity/EntityType$Builder",
            mixins: &[(
                ENTITY_TYPE_BUILDER_MIXIN_CLASS,
                ENTITY_TYPE_BUILDER_MIXIN_SHA256,
            )],
            plugins: &[],
            dependencies: &[],
            votes: Votes::Settled,
        },
    )
}

/// Check whether `BlockEntityType` is only targeted by audited mixins whose `<init>` effects are
/// accounted for (mutable `HashSet` snapshot + counted `BlockEntityType#<init>`), with pinned
/// filter-only plugins, clean refmaps, no unvisited configs, and pinned harmless extensions.
fn verified_block_entity_init_mixins(
    env: &mut JNIEnv,
    session: u64,
    host: &horizon_native_java::StdHost,
) -> bool {
    verify_audited_target_mixins(
        host,
        env,
        session,
        &Audit {
            target: OWNER,
            mixins: AUDITED_BLOCK_ENTITY_INIT_MIXINS,
            plugins: AUDITED_BLOCK_ENTITY_PLUGINS,
            dependencies: &[],
            votes: Votes::Settled,
        },
    )
}

/// GameMixins.targeted is only a snapshot. A config queued since the last
/// transformation can still target *any* of the modeled classes. Check live
/// state on each boxed operation, even when the target index has no hits.
pub(super) fn selection_complete(env: &mut JNIEnv) -> bool {
    selection_refusal(env).is_none()
}

/// The first check of [`selection_complete`] that fails, in order. `None`: complete.
pub(super) fn selection_refusal(env: &mut JNIEnv) -> Option<&'static str> {
    fn check(env: &mut JNIEnv) -> jni::errors::Result<Option<&'static str>> {
        let loader = env
            .get_static_field("decaf/rt/Driver", "loader", "Ldecaf/rt/ModClassLoader;")?
            .l()?;
        if loader.is_null() {
            // Direct bridge sessions have no mod loader or Sponge selection.
            return Ok(None);
        }
        if !env.is_instance_of(&loader, "decaf/rt/fabric/FabricClassLoader")? {
            return Ok(Some("selection_loader_unknown"));
        }
        if env.get_field(&loader, "reselected", "Z")?.z()? {
            return Ok(Some("selection_repeated"));
        }
        let weaver = env
            .get_field(&loader, "weaving", "Ldecaf/rt/mixin/Weaving;")?
            .l()?;
        if weaver.is_null() {
            // No configs: FabricClassLoader never starts Sponge.
            return Ok(None);
        }
        if !env.is_instance_of(&weaver, "decaf/rt/mixin/impl/MixinWeaver")? {
            return Ok(Some("selection_weaver_unknown"));
        }
        if !env.get_field(&weaver, "started", "Z")?.z()? {
            return Ok(Some("selection_not_started"));
        }
        if env.get_field(&weaver, "selectedLate", "Z")?.z()? {
            return Ok(Some("selection_late"));
        }
        if !env
            .get_field(&weaver, "selectionGlobal", "Ljava/lang/String;")?
            .l()?
            .is_null()
        {
            return Ok(Some("selection_globally_uncertain"));
        }
        if !env
            .get_field(&weaver, "failure", "Ljava/lang/String;")?
            .l()?
            .is_null()
        {
            return Ok(Some("selection_failed"));
        }
        if env
            .call_static_method(
                "org/spongepowered/asm/mixin/Mixins",
                "getUnvisitedCount",
                "()I",
                &[],
            )?
            .i()?
            != 0
        {
            return Ok(Some("selection_unvisited_config"));
        }
        if env
            .call_method(&weaver, "selectedConfigCount", "()I", &[])?
            .i()?
            != env.get_field(&weaver, "selectedRead", "I")?.i()?
        {
            return Ok(Some("selection_config_unread"));
        }
        let configs = env
            .get_field(&weaver, "configs", "Ldecaf/rt/mixin/impl/Configs;")?
            .l()?;
        Ok(env
            .get_field(&configs, "incomplete", "Z")?
            .z()?
            .then_some("selection_config_incomplete"))
    }
    check(env).unwrap_or_else(|_| {
        clear_pending_exception(env);
        Some("selection_query_failed")
    })
}

pub(super) fn is_owner(owner: &str) -> bool {
    matches!(owner, FABRIC_BUILDER | EXTENDED | OWNER | FABRIC_TYPE)
}

pub(super) fn constructor(route: &Route) -> bool {
    route.is_constructor && route.member.owner == OWNER && route.member.descriptor == BE_INIT_DESC
}

pub(crate) enum Call<'l> {
    /// `FabricBlockEntityTypeBuilder.create(factory, blocks...)`
    Create {
        factory: JObject<'l>,
        blocks: Vec<JObject<'l>>,
        session: u64,
    },
    /// `FabricBlockEntityTypeBuilder.addBlock` / `addBlocks`
    AddBlocks {
        receiver: JObject<'l>,
        blocks: Vec<JObject<'l>>,
    },
    /// `FabricBlockEntityTypeBuilder.build()` / `build(Type)`
    Build {
        factory: JObject<'l>,
        blocks_set: JObject<'l>,
        can_cmd: JObject<'l>,
        can_cmd_value: Option<bool>,
        uncertain_op: bool,
        count_super_init: bool,
        session: u64,
    },
    /// Direct BlockEntityType or ExtendedBlockEntityType construction aliases the caller's
    /// live set.
    InitType {
        receiver: JObject<'l>,
        id: i64,
        /// [`OWNER`], which has no command flag, or [`EXTENDED`].
        class: &'static str,
        count_init: bool,
        factory: JObject<'l>,
        valid_blocks_set: JObject<'l>,
        blocks: Vec<JObject<'l>>,
        can_cmd: JObject<'l>,
        can_cmd_value: Option<bool>,
        uncertain_op: bool,
        session: u64,
    },
    /// `BlockEntityType.isValid(BlockState)`
    IsValid {
        valid_blocks: JObject<'l>,
        state: JObject<'l>,
    },
}

/// Wrap a `FabricBlockEntityTypeBuilder$Factory` into a real `BlockEntityType$BlockEntitySupplier`
/// via `MethodHandleProxies.asInterfaceInstance`, matching `factory::create` in Fabric API 24.1.15.
fn wrap_factory_as_supplier<'l>(
    env: &mut JNIEnv<'l>,
    factory: &JObject<'l>,
) -> Result<JObject<'l>, Fail> {
    let lookup = env
        .call_static_method(
            "java/lang/invoke/MethodHandles",
            "publicLookup",
            "()Ljava/lang/invoke/MethodHandles$Lookup;",
            &[],
        )?
        .l()?;
    let factory_cls = env.find_class(FACTORY)?;
    let supplier_cls = env.find_class(SUPPLIER_CLASS)?;
    let be_cls = env.find_class(BLOCK_ENTITY)?;
    let pos_cls = env.find_class(BLOCK_POS)?;
    let state_cls = env.find_class(BLOCK_STATE)?;
    let class_cls = env.find_class("java/lang/Class")?;
    let params = env.new_object_array(2, &class_cls, JObject::null())?;
    env.set_object_array_element(&params, 0, &pos_cls)?;
    env.set_object_array_element(&params, 1, &state_cls)?;
    let mt = env
        .call_static_method(
            "java/lang/invoke/MethodType",
            "methodType",
            "(Ljava/lang/Class;[Ljava/lang/Class;)Ljava/lang/invoke/MethodType;",
            &[JValue::Object(&be_cls), JValue::Object(&params)],
        )?
        .l()?;
    let create_name = env.new_string("create")?;
    let mh = env
        .call_method(
            &lookup,
            "findVirtual",
            "(Ljava/lang/Class;Ljava/lang/String;Ljava/lang/invoke/MethodType;)Ljava/lang/invoke/MethodHandle;",
            &[
                JValue::Object(&factory_cls),
                JValue::Object(&create_name),
                JValue::Object(&mt),
            ],
        )?
        .l()?;
    let bound = env
        .call_method(
            &mh,
            "bindTo",
            "(Ljava/lang/Object;)Ljava/lang/invoke/MethodHandle;",
            &[JValue::Object(factory)],
        )?
        .l()?;
    Ok(env
        .call_static_method(
            "java/lang/invoke/MethodHandleProxies",
            "asInterfaceInstance",
            "(Ljava/lang/Class;Ljava/lang/invoke/MethodHandle;)Ljava/lang/Object;",
            &[JValue::Object(&supplier_cls), JValue::Object(&bound)],
        )?
        .l()?)
}

impl<'l> Call<'l> {
    pub(super) fn run(self, env: &mut JNIEnv<'l>) -> Result<JObject<'l>, Fail> {
        match self {
            Self::Create {
                factory,
                blocks,
                session,
            } => {
                let marker = JObject::null();
                let builder = env.new_object(
                    FABRIC_BUILDER,
                    "(Ldecaf/rt/Marker;)V",
                    &[JValue::Object(&marker)],
                )?;
                let set = env.new_object("java/util/HashSet", "()V", &[])?;
                for block in &blocks {
                    let _ = env.call_method(
                        &set,
                        "add",
                        "(Ljava/lang/Object;)Z",
                        &[JValue::Object(block)],
                    )?;
                }
                env.set_field(&builder, "factory", FACTORY_DESC, JValue::Object(&factory))?;
                env.set_field(&builder, "blocks", "Ljava/util/Set;", JValue::Object(&set))?;
                let null_bool = JObject::null();
                env.set_field(
                    &builder,
                    "canPotentiallyExecuteCommands",
                    "Ljava/lang/Boolean;",
                    JValue::Object(&null_bool),
                )?;
                retrying(env, |state, env| {
                    if state.session_id != session {
                        return Err(Fail::Refuse("stale block entity builder".into()));
                    }
                    let val = state.decode_value(env, &builder, &format!("L{FABRIC_BUILDER};"))?;
                    let Some(id) = state
                        .handles
                        .id(&val)
                        .filter(|id| state.handles.java_origin(*id))
                    else {
                        return Err(Fail::Refuse("block entity builder missing handle".into()));
                    };
                    state.handles.mark_record(id, KIND_BUILDER);
                    Ok(env.new_local_ref(&builder)?)
                })
            }
            Self::AddBlocks { receiver, blocks } => {
                let set = env.get_field(&receiver, "blocks", "Ljava/util/Set;")?.l()?;
                if set.is_null() {
                    return Err(Fail::Refuse(
                        "block entity builder lost its block set".into(),
                    ));
                }
                for block in &blocks {
                    let _ = env.call_method(
                        &set,
                        "add",
                        "(Ljava/lang/Object;)Z",
                        &[JValue::Object(block)],
                    )?;
                }
                Ok(receiver)
            }
            Self::Build {
                factory,
                blocks_set,
                can_cmd,
                can_cmd_value,
                uncertain_op,
                count_super_init,
                session,
            } => {
                let supplier = wrap_factory_as_supplier(env, &factory)?;
                let snapshot = env.new_object(
                    "java/util/HashSet",
                    "(Ljava/util/Collection;)V",
                    &[JValue::Object(&blocks_set)],
                )?;
                let array = JObjectArray::from(
                    env.call_method(&snapshot, "toArray", "()[Ljava/lang/Object;", &[])?
                        .l()?,
                );
                let len = env.get_array_length(&array)?;
                let mut block_objs = Vec::with_capacity(len as usize);
                for i in 0..len {
                    block_objs.push(env.get_object_array_element(&array, i)?);
                }
                let marker = JObject::null();
                let product =
                    env.new_object(EXTENDED, "(Ldecaf/rt/Marker;)V", &[JValue::Object(&marker)])?;
                // P1-5: Populate `product.factory` (`BlockEntitySupplier`) instead of leaving null.
                env.set_field(&product, "factory", SUPPLIER, JValue::Object(&supplier))?;
                env.set_field(
                    &product,
                    "validBlocks",
                    "Ljava/util/Set;",
                    JValue::Object(&snapshot),
                )?;
                env.set_field(
                    &product,
                    "canPotentiallyExecuteCommands",
                    "Ljava/lang/Boolean;",
                    JValue::Object(&can_cmd),
                )?;
                let mut super_init_counted = false;
                let mut pending_holder: Option<Value> = None;
                retrying(env, |state, env| {
                    if state.session_id != session {
                        return Err(Fail::Refuse("stale block entity build".into()));
                    }
                    let product_val =
                        state.decode_value(env, &product, &format!("L{EXTENDED};"))?;
                    let Some(id) = state
                        .handles
                        .id(&product_val)
                        .filter(|id| state.handles.java_origin(*id))
                    else {
                        return Err(Fail::Refuse("block entity type missing handle".into()));
                    };
                    if count_super_init && !super_init_counted {
                        state.record_block_entity_init()?;
                        super_init_counted = true;
                    }
                    let mut decoded_blocks = Vec::with_capacity(block_objs.len());
                    for block in &block_objs {
                        decoded_blocks.push(state.decode_value(env, block, BLOCK_DESC)?);
                    }
                    let _ = state.backend.host().register_jvm_block_entity_type(
                        &product_val,
                        true,
                        decoded_blocks,
                        can_cmd_value,
                        uncertain_op,
                    );
                    state.install_block_entity_holder(
                        env,
                        &product_val,
                        id,
                        &product,
                        &mut pending_holder,
                    )?;
                    state.handles.mark_record(
                        id,
                        if uncertain_op {
                            KIND_EXTENDED_BE_TYPE_UNCERTAIN_OP
                        } else {
                            KIND_EXTENDED_BE_TYPE
                        },
                    );
                    Ok(env.new_local_ref(&product)?)
                })
            }
            Self::InitType {
                receiver,
                id,
                class,
                count_init,
                factory,
                valid_blocks_set,
                blocks,
                can_cmd,
                can_cmd_value,
                uncertain_op,
                session,
            } => {
                let extended = class == EXTENDED;
                // P1-5: Store the caller's live `Set` directly (aliasing `HashSet` etc. exactly
                // like MC 26.3 `BlockEntityType.<init>`), instead of copying into a disconnected set.
                env.set_field(&receiver, "factory", SUPPLIER, JValue::Object(&factory))?;
                env.set_field(
                    &receiver,
                    "validBlocks",
                    "Ljava/util/Set;",
                    JValue::Object(&valid_blocks_set),
                )?;
                if extended {
                    env.set_field(
                        &receiver,
                        "canPotentiallyExecuteCommands",
                        "Ljava/lang/Boolean;",
                        JValue::Object(&can_cmd),
                    )?;
                }
                let mut init_counted = false;
                let mut pending_holder: Option<Value> = None;
                retrying(env, |state, env| {
                    if state.session_id != session
                        || !state.handles.java_origin(id)
                        || state.handles.record(id) != 0
                    {
                        return Err(Fail::Refuse("stale block entity type constructor".into()));
                    }
                    let product_val = state.decode_value(env, &receiver, &format!("L{class};"))?;
                    // Before the holder, whose row records the counts it was made under.
                    if count_init && !init_counted {
                        state.record_block_entity_init()?;
                        init_counted = true;
                    }
                    let mut decoded_blocks = Vec::with_capacity(blocks.len());
                    for block in &blocks {
                        decoded_blocks.push(state.decode_value(env, block, BLOCK_DESC)?);
                    }
                    let _ = state.backend.host().register_jvm_block_entity_type(
                        &product_val,
                        extended,
                        decoded_blocks,
                        can_cmd_value,
                        uncertain_op,
                    );
                    let held = state.install_block_entity_holder(
                        env,
                        &product_val,
                        id,
                        &receiver,
                        &mut pending_holder,
                    )?;
                    if !extended && !held && !init_counted {
                        // The real constructor stored a holder this product lacks.
                        state.record_block_entity_init()?;
                        init_counted = true;
                    }
                    state.handles.mark_record(
                        id,
                        if !extended {
                            KIND_BE_TYPE
                        } else if uncertain_op {
                            KIND_EXTENDED_BE_TYPE_UNCERTAIN_OP
                        } else {
                            KIND_EXTENDED_BE_TYPE
                        },
                    );
                    Ok(JObject::null())
                })
            }
            Self::IsValid {
                valid_blocks,
                state,
            } => {
                let before = item_values::counted_total(env)?;
                let block = env
                    .call_method(&state, "getBlock", format!("(){BLOCK_DESC}"), &[])?
                    .l()?;
                if item_values::counted_total(env)? != before {
                    return Err(Fail::Counted);
                }
                let contains = env
                    .call_method(
                        &valid_blocks,
                        "contains",
                        "(Ljava/lang/Object;)Z",
                        &[JValue::Object(&block)],
                    )?
                    .z()?;
                Ok(env
                    .call_static_method(
                        "java/lang/Boolean",
                        "valueOf",
                        "(Z)Ljava/lang/Boolean;",
                        &[JValue::Bool(u8::from(contains))],
                    )?
                    .l()?)
            }
        }
    }
}

fn npe(message: &str) -> Fail {
    Fail::Throw {
        class: "java/lang/NullPointerException".into(),
        message: Some(message.into()),
    }
}

fn npe_none(env: &mut JNIEnv) -> Fail {
    if let Ok(ex) = env.new_object("java/lang/NullPointerException", "()V", &[]) {
        let _ = env.throw(jni::objects::JThrowable::from(ex));
        return Fail::Jni;
    }
    Fail::Throw {
        class: "java/lang/NullPointerException".into(),
        message: None,
    }
}

impl State {
    /// Count `BlockEntityType.<init>` without refusing the product.
    fn record_block_entity_init(&mut self) -> Result<(), Fail> {
        let init = MethodRef {
            owner: OWNER.into(),
            name: "<init>".into(),
            descriptor: BE_INIT_DESC.into(),
        };
        self.backend
            .model_context()
            .record_unknown_host_call(&init)
            .map_err(native_fail)
    }

    /// What both direct constructors store. `None`: the call has to count.
    fn block_entity_operands<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        args: &JObjectArray,
    ) -> Result<Option<ConstructorOperands<'l>>, Fail> {
        let factory = env.get_object_array_element(args, 0)?;
        let set = env.get_object_array_element(args, 1)?;
        if !factory.is_null() {
            if !self.is_instance_of(env, &factory, SUPPLIER_CLASS)? {
                return Ok(None);
            }
            self.refuse_placeholder_object(env, &factory, SUPPLIER)?;
        }
        if set.is_null() {
            return Ok(None);
        }
        let blocks = self.read_safe_block_collection(env, &set)?;
        Ok(blocks.map(|blocks| (factory, set, blocks)))
    }

    /// Read elements from a verified standard JDK collection (`SAFE_JDK_COLLECTIONS`), verifying
    /// every non-null element is a `Block` and not a counted placeholder. Returns `Ok(None)` if
    /// the collection is a non-whitelisted custom `Collection` subclass (never calling mod code).
    fn read_safe_block_collection<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        collection: &JObject,
    ) -> Result<Option<Vec<JObject<'l>>>, Fail> {
        let cls = env.get_object_class(collection)?;
        let cls_name: JString = env
            .call_method(&cls, "getName", "()Ljava/lang/String;", &[])?
            .l()?
            .into();
        let cls_name: String = env.get_string(&cls_name)?.into();
        if !SAFE_JDK_COLLECTIONS.contains(&cls_name.as_str()) {
            return Ok(None);
        }
        let array = JObjectArray::from(
            env.call_method(collection, "toArray", "()[Ljava/lang/Object;", &[])?
                .l()?,
        );
        let len = env.get_array_length(&array)?;
        let mut out = Vec::with_capacity(len as usize);
        for i in 0..len {
            let elem = env.get_object_array_element(&array, i)?;
            if !elem.is_null() {
                if !self.is_instance_of(env, &elem, BLOCK)? {
                    return Ok(None);
                }
                self.refuse_placeholder_object(env, &elem, BLOCK_DESC)?;
            }
            out.push(elem);
        }
        Ok(Some(out))
    }

    fn read_block_array<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        array_obj: &JObject,
    ) -> Result<Vec<JObject<'l>>, Fail> {
        let array = JObjectArray::from(env.new_local_ref(array_obj)?);
        let len = env.get_array_length(&array)?;
        let mut out = Vec::with_capacity(len as usize);
        for i in 0..len {
            let elem = env.get_object_array_element(&array, i)?;
            if !elem.is_null() {
                if !self.is_instance_of(env, &elem, BLOCK)? {
                    return Err(Fail::Refuse("invalid block array element".into()));
                }
                self.refuse_placeholder_object(env, &elem, BLOCK_DESC)?;
            }
            out.push(elem);
        }
        Ok(out)
    }

    pub(super) fn block_entity_answer<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        route: &Route,
        receiver: Option<&Value>,
        recv: &JObject,
        args: Option<&JObjectArray>,
    ) -> Result<Option<Produced<'l>>, Fail> {
        let r = &route.member;
        let owner = r.owner.as_str();
        if !is_owner(owner) {
            return Ok(None);
        }
        // P1-2: Never fall through to ungated `StdHost` on an unpinned surface!
        if !self.facts.pinned_fabric_surface()
            || !self.routes.uses_facts(&self.facts)
            || !is_shim_class(owner)
            || self.facts.class(owner).is_none()
        {
            return self.count_entity_call(r);
        }
        let args = args.filter(|a| !a.is_null());
        let arity = args.map_or(Ok(0), |a| env.get_array_length(a))? as usize;
        let name = r.name.as_str();
        let desc = r.descriptor.as_str();

        // --- FabricBlockEntityTypeBuilder ---
        if owner == FABRIC_BUILDER {
            if self.mixin_targeted(env, &[FABRIC_BUILDER])?
                || self.backend.host().entity_owner_hooked(FABRIC_BUILDER)
            {
                return self.count_entity_call(r);
            }
            if route.kind == RouteKind::Static
                && recv.is_null()
                && name == "create"
                && desc == format!("({FACTORY_DESC}[{BLOCK_DESC})L{FABRIC_BUILDER};")
                && arity == 2
            {
                let args = args.unwrap();
                let factory = env.get_object_array_element(args, 0)?;
                let blocks_arr = env.get_object_array_element(args, 1)?;
                if !factory.is_null() {
                    self.refuse_placeholder_object(env, &factory, FACTORY_DESC)?;
                }
                if blocks_arr.is_null() {
                    self.backend.host_calls += 1;
                    return Err(npe(
                        "Cannot read the array length because \"<local3>\" is null",
                    ));
                }
                let blocks = self.read_block_array(env, &blocks_arr)?;
                self.backend.host_calls += 1;
                return Ok(Some(Produced::EntityData(entity_data::Call::BlockEntity(
                    Call::Create {
                        factory,
                        blocks,
                        session: self.session_id,
                    },
                ))));
            }
            let Some(receiver) = receiver else {
                return self.count_entity_call(r);
            };
            if route.kind != RouteKind::Virtual
                || !java_allocated(receiver)
                || !self.is_instance_of(env, recv, FABRIC_BUILDER)?
            {
                return self.count_entity_call(r);
            }
            let Some(id) = self
                .handles
                .id(receiver)
                .filter(|id| self.handles.java_origin(*id))
            else {
                return self.count_entity_call(r);
            };
            let kind = self.handles.record(id);
            if !matches!(kind, KIND_BUILDER | KIND_BUILDER_UNCERTAIN_OP) {
                return self.count_entity_call(r);
            }
            match (name, desc, arity) {
                ("addBlock", d, 1) if d == format!("({BLOCK_DESC})L{FABRIC_BUILDER};") => {
                    let block = env.get_object_array_element(args.unwrap(), 0)?;
                    if !block.is_null() {
                        if !self.is_instance_of(env, &block, BLOCK)? {
                            return self.count_entity_call(r);
                        }
                        self.refuse_placeholder_object(env, &block, BLOCK_DESC)?;
                    }
                    self.backend.host_calls += 1;
                    return Ok(Some(Produced::EntityData(entity_data::Call::BlockEntity(
                        Call::AddBlocks {
                            receiver: env.new_local_ref(recv)?,
                            blocks: vec![block],
                        },
                    ))));
                }
                ("addBlocks", d, 1) if d == format!("([{BLOCK_DESC})L{FABRIC_BUILDER};") => {
                    let arr = env.get_object_array_element(args.unwrap(), 0)?;
                    if arr.is_null() {
                        self.backend.host_calls += 1;
                        return Err(npe(
                            "Cannot read the array length because \"<local3>\" is null",
                        ));
                    }
                    let blocks = self.read_block_array(env, &arr)?;
                    self.backend.host_calls += 1;
                    return Ok(Some(Produced::EntityData(entity_data::Call::BlockEntity(
                        Call::AddBlocks {
                            receiver: env.new_local_ref(recv)?,
                            blocks,
                        },
                    ))));
                }
                ("addBlocks", d, 1)
                    if d == format!("(Ljava/util/Collection;)L{FABRIC_BUILDER};") =>
                {
                    let coll = env.get_object_array_element(args.unwrap(), 0)?;
                    if coll.is_null() {
                        self.backend.host_calls += 1;
                        return Err(npe(
                            "Cannot invoke \"java.util.Collection.iterator()\" because \"c\" is null",
                        ));
                    }
                    let Some(blocks) = self.read_safe_block_collection(env, &coll)? else {
                        return self.count_entity_call(r);
                    };
                    self.backend.host_calls += 1;
                    return Ok(Some(Produced::EntityData(entity_data::Call::BlockEntity(
                        Call::AddBlocks {
                            receiver: env.new_local_ref(recv)?,
                            blocks,
                        },
                    ))));
                }
                ("canPotentiallyExecuteCommands", d, 1)
                    if d == format!("(Z)L{FABRIC_BUILDER};") =>
                {
                    let flag = self.record_operand(env, args.unwrap(), 0, "Z")?.z()?;
                    let tainted = self.backend.host().is_counted_numeric_answered();
                    let boxed = env
                        .call_static_method(
                            "java/lang/Boolean",
                            "valueOf",
                            "(Z)Ljava/lang/Boolean;",
                            &[JValue::Bool(u8::from(flag))],
                        )?
                        .l()?;
                    env.set_field(
                        recv,
                        "canPotentiallyExecuteCommands",
                        "Ljava/lang/Boolean;",
                        JValue::Object(&boxed),
                    )?;
                    self.handles.mark_record(
                        id,
                        if tainted {
                            KIND_BUILDER_UNCERTAIN_OP
                        } else {
                            KIND_BUILDER
                        },
                    );
                    self.backend.host_calls += 1;
                    return Ok(Some(Produced::GlobalObject(env.new_local_ref(recv)?)));
                }
                ("build", d, 0) if d == format!("()L{OWNER};") => {
                    return self.build_fabric_block_entity(env, r, recv, kind);
                }
                ("build", d, 1)
                    if d == format!("(Lcom/mojang/datafixers/types/Type;)L{OWNER};") =>
                {
                    // Fabric API 24.1.15 `build(Type<?>)` ignores the deprecated `dataFixer`
                    // argument and delegates straight to `build()`.
                    return self.build_fabric_block_entity(env, r, recv, kind);
                }
                _ => {
                    return self.count_entity_call(r);
                }
            }
        }

        // --- ExtendedBlockEntityType / BlockEntityType / FabricBlockEntityType ---
        if route.kind != RouteKind::Virtual || recv.is_null() {
            return Ok(None);
        }
        let Some(receiver) = receiver else {
            return Ok(None);
        };
        self.settle_valid_block_add(r, receiver);
        let extended_targeted = self.mixin_targeted(env, &[EXTENDED])?
            || !owner_known(env, EXTENDED)
            || self.backend.host().entity_owner_hooked(EXTENDED);
        let be_targeted = self.mixin_targeted(env, &[OWNER])?;
        let be_clinit_hidden =
            !owner_known(env, OWNER) || self.backend.host().entity_owner_hooked(OWNER);
        let be_types_targeted = self.mixin_targeted(env, &[BLOCK_ENTITY_TYPES])?
            || !owner_known(env, BLOCK_ENTITY_TYPES)
            || self.backend.host().entity_owner_hooked(BLOCK_ENTITY_TYPES);
        let fabric_type_targeted = self.mixin_targeted(env, &[FABRIC_TYPE])?
            || !owner_known(env, FABRIC_TYPE)
            || self.backend.host().entity_owner_hooked(FABRIC_TYPE);

        // Direct constructors `BlockEntityType.<init>` / `ExtendedBlockEntityType.<init>`
        if route.is_constructor {
            if !java_allocated(receiver) {
                return self.count_entity_call(r);
            }
            let Some(id) = self
                .handles
                .id(receiver)
                .filter(|id| self.handles.java_origin(*id))
            else {
                return self.count_entity_call(r);
            };
            if self.handles.record(id) != 0 {
                return self.count_entity_call(r);
            }
            if owner == OWNER && desc == BE_INIT_DESC && arity == 2 {
                let args = args.unwrap();
                let set = env.get_object_array_element(args, 1)?;
                // Server-side `BlockEntityBuilders` loader-local `ExtendedBlockEntityType`
                // owns the product even outside the registry window. Its parent call
                // still counts. Only block_entity_fields may install a registry holder.
                let loader_local_product = !set.is_null()
                    && self.supports_transfer_api()
                    && env
                        .call_static_method(
                            "decaf/rt/fabric/BlockEntityBuilders",
                            "constructorProduct",
                            "(Ljava/lang/Object;Ljava/lang/Object;)Z",
                            &[JValue::Object(recv), JValue::Object(&set)],
                        )
                        .and_then(|v| v.z())
                        .unwrap_or_else(|_| {
                            clear_pending_exception(env);
                            false
                        });
                if loader_local_product {
                    return Ok(None);
                }
                // A mod subclass can override what this module answers for the product. After
                // the freeze, `createIntrusiveHolder` (bci 9) throws.
                if !matches!(receiver, Value::Host(h) if h.class() == Some(OWNER))
                    || !self.before_freeze
                {
                    return self.count_entity_call(r);
                }
                // Of the audited Mixins only Fabric's changes a vanilla field in `<init>`: at RETURN
                // it copies a `validBlocks` that is no `HashSet`. Every other set `SAFE_JDK_COLLECTIONS`
                // admits is immutable, so the alias kept here has the copy's contents. What
                // could tell them apart (`addValidBlock`, a field read) counts.
                let hooked = be_targeted || be_clinit_hidden;
                if hooked
                    && !verified_block_entity_init_mixins(env, self.session_id, self.backend.host())
                {
                    return self.count_entity_call(r);
                }
                let Some((factory, set, blocks)) = self.block_entity_operands(env, args)? else {
                    return self.count_entity_call(r);
                };
                if self.registry_initialization == Some(true) {
                    self.require_initialized("net/minecraft/core/Holder$Reference")?;
                }
                self.backend.host_calls += 1;
                return Ok(Some(Produced::EntityData(entity_data::Call::BlockEntity(
                    Call::InitType {
                        receiver: env.new_local_ref(recv)?,
                        id,
                        class: OWNER,
                        count_init: hooked,
                        factory,
                        valid_blocks_set: set,
                        blocks,
                        can_cmd: JObject::null(),
                        can_cmd_value: None,
                        uncertain_op: false,
                        session: self.session_id,
                    },
                ))));
            }
            if owner == EXTENDED && desc == EXTENDED_INIT_DESC && arity == 3 {
                if extended_targeted || be_targeted || be_clinit_hidden {
                    return self.count_entity_call(r);
                }
                let args = args.unwrap();
                let can_cmd = env.get_object_array_element(args, 2)?;
                let Some((factory, set, blocks)) = self.block_entity_operands(env, args)? else {
                    return self.count_entity_call(r);
                };
                let can_cmd_value = if can_cmd.is_null() {
                    None
                } else {
                    Some(env.call_method(&can_cmd, "booleanValue", "()Z", &[])?.z()?)
                };
                let uncertain_op =
                    can_cmd_value.is_some() && self.backend.host().is_counted_numeric_answered();
                if self.registry_initialization == Some(true)
                    && self
                        .facts
                        .class("net/minecraft/core/Holder$Reference")
                        .is_some()
                {
                    self.require_initialized("net/minecraft/core/Holder$Reference")?;
                }
                self.backend.host_calls += 1;
                return Ok(Some(Produced::EntityData(entity_data::Call::BlockEntity(
                    Call::InitType {
                        receiver: env.new_local_ref(recv)?,
                        id,
                        class: EXTENDED,
                        count_init: false,
                        factory,
                        valid_blocks_set: set,
                        blocks,
                        can_cmd,
                        can_cmd_value,
                        uncertain_op,
                        session: self.session_id,
                    },
                ))));
            }
            return self.count_entity_call(r);
        }

        // Instance methods on tracked `BlockEntityType` / `ExtendedBlockEntityType`.
        // Also handle vanilla `BlockEntityTypes.*` `onlyOpCanSetNbt()` when untargeted.
        if matches!(owner, OWNER | EXTENDED)
            && name == "onlyOpCanSetNbt"
            && desc == "()Z"
            && arity == 0
        {
            if owner == EXTENDED && extended_targeted {
                return self.count_entity_call(r);
            }
            if java_allocated(receiver)
                && let Some(id) = self
                    .handles
                    .id(receiver)
                    .filter(|id| self.handles.java_origin(*id))
            {
                let kind = self.handles.record(id);
                if matches!(
                    kind,
                    KIND_EXTENDED_BE_TYPE | KIND_EXTENDED_BE_TYPE_UNCERTAIN_OP
                ) {
                    if extended_targeted {
                        return self.count_entity_call(r);
                    }
                    let explicit = env
                        .get_field(recv, "canPotentiallyExecuteCommands", "Ljava/lang/Boolean;")?
                        .l()?;
                    if !explicit.is_null() {
                        if kind == KIND_EXTENDED_BE_TYPE_UNCERTAIN_OP {
                            return self.count_entity_call(r);
                        }
                        let val = env
                            .call_method(&explicit, "booleanValue", "()Z", &[])?
                            .z()?;
                        self.backend.host_calls += 1;
                        return Ok(Some(Produced::Value(
                            Value::Int(i32::from(val)),
                            Arc::clone(&route.result),
                        )));
                    }
                    // `canPotentiallyExecuteCommands == null` delegates to `super.onlyOpCanSetNbt()`
                    // which checks `BlockEntityTypes.OP_ONLY_CUSTOM_DATA`.
                    if be_targeted || be_clinit_hidden || be_types_targeted {
                        return self.count_entity_call(r);
                    }
                    self.backend.host_calls += 1;
                    return Ok(Some(Produced::Value(
                        Value::Int(0),
                        Arc::clone(&route.result),
                    )));
                }
            }
            if be_targeted || be_clinit_hidden || be_types_targeted {
                return self.count_entity_call(r);
            }
            if let Some(Some(flag)) = self
                .backend
                .host()
                .block_entity_only_op_can_set_nbt(receiver)
            {
                self.backend.host_calls += 1;
                return Ok(Some(Produced::Value(
                    Value::Int(i32::from(flag)),
                    Arc::clone(&route.result),
                )));
            }
            // P2-2: Never return `Ok(None)` to fall through to a neutral `0`/`false`.
            return self.count_entity_call(r);
        }

        // Fabric adds the method to BlockEntityType. A mod compiled against
        // that class calls it directly. Do not infer the contents of either
        // vanilla set or change what isValid, accessors or lookups can see.
        if owner == OWNER
            && name == "addValidBlock"
            && desc == format!("({BLOCK_DESC})V")
            && arity == 1
            && matches!(
                horizon_native_java::StdHost::vanilla_block_entity_type(receiver),
                Some("minecraft:sign" | "minecraft:hanging_sign")
            )
            && !fabric_type_targeted
            && self.before_freeze
            && self.fabric_valid_blocks_known(env)
        {
            let block = env.get_object_array_element(args.unwrap(), 0)?;
            if block.is_null() {
                self.backend.host_calls += 1;
                return Err(npe("block"));
            }
            self.refuse_placeholder_object(env, &block, BLOCK_DESC)?;
            // HashSet.add may run the block's methods, including compareTo
            // in a tree bin. Check the full class chain and its Mixins.
            if !self.is_instance_of(env, &block, BLOCK)? || !self.plain_key(env, &block)? {
                return self.count_entity_call(r);
            }
            self.backend.host_calls += 1;
            self.backend
                .model_context()
                .record_unknown_host_call(&MethodRef {
                    owner: "decaf/BlockEntityType".into(),
                    name: "<valid block not delivered>".into(),
                    descriptor: "()V".into(),
                })
                .map_err(native_fail)?;
            return Ok(Some(Produced::Value(
                Value::Void,
                Arc::clone(&route.result),
            )));
        }

        if !java_allocated(receiver) {
            if !route.reference_result() {
                return self.count_entity_call(r);
            }
            // P1-2/P2-2: Count modeled methods on untracked receivers directly instead of falling through.
            if matches!(
                (name, desc, arity),
                ("isValid", _, 1) | ("builtInRegistryHolder", _, 0) | ("addValidBlock", _, 1)
            ) {
                return self.count_entity_call(r);
            }
            return Ok(None);
        }
        let Some(id) = self
            .handles
            .id(receiver)
            .filter(|id| self.handles.java_origin(*id))
        else {
            return self.count_entity_call(r);
        };
        let kind = self.handles.record(id);
        let holder_getter = matches!(owner, OWNER | EXTENDED)
            && name == "builtInRegistryHolder"
            && desc == format!("(){HOLDER}")
            && arity == 0;
        if !matches!(
            kind,
            KIND_BE_TYPE | KIND_EXTENDED_BE_TYPE | KIND_EXTENDED_BE_TYPE_UNCERTAIN_OP
        ) && !(kind == KIND_LOADER_PRODUCT && holder_getter)
        {
            return self.count_entity_call(r);
        }

        // `BlockEntityType.isValid(BlockState)`
        if matches!(owner, OWNER | EXTENDED)
            && name == "isValid"
            && desc == format!("({BLOCK_STATE_DESC})Z")
            && arity == 1
        {
            if be_targeted || be_clinit_hidden || extended_targeted {
                return self.count_entity_call(r);
            }
            let state = env.get_object_array_element(args.unwrap(), 0)?;
            if state.is_null() {
                self.backend.host_calls += 1;
                return Err(npe(
                    "Cannot invoke \"net.minecraft.world.level.block.state.BlockState.getBlock()\" because \"state\" is null",
                ));
            }
            if !self.is_instance_of(env, &state, BLOCK_STATE)? {
                return self.count_entity_call(r);
            }
            self.refuse_placeholder_object(env, &state, BLOCK_STATE_DESC)?;
            let valid_blocks = env.get_field(recv, "validBlocks", "Ljava/util/Set;")?.l()?;
            if valid_blocks.is_null() {
                return self.count_entity_call(r);
            }
            self.backend.host_calls += 1;
            return Ok(Some(Produced::EntityData(entity_data::Call::BlockEntity(
                Call::IsValid {
                    valid_blocks,
                    state,
                },
            ))));
        }

        // `BlockEntityType.builtInRegistryHolder()`
        if holder_getter {
            // The initializer proof only covers the stored reference. Check
            // the actual method independently before exposing that reference.
            if !self.backend.host().game_method_exact(OWNER, name, desc)
                || ((be_targeted || be_clinit_hidden)
                    && !verified_block_entity_init_mixins(
                        env,
                        self.session_id,
                        self.backend.host(),
                    ))
                || extended_targeted
            {
                return self.count_entity_call(r);
            }
            let holder = env.get_field(recv, "builtInRegistryHolder", HOLDER)?.l()?;
            if holder.is_null() {
                return self.count_entity_call(r);
            }
            self.backend.host_calls += 1;
            return Ok(Some(Produced::GlobalObject(holder)));
        }

        // P1-3: `FabricBlockEntityType.addValidBlock(Block)` is a default interface method that
        // throws `AssertionError("Implemented in Mixin")` unless Fabric's `BlockEntityTypeMixin`
        // is woven into `BlockEntityType`. Never silently mutate when the Mixin is absent!
        if matches!(owner, FABRIC_TYPE | OWNER | EXTENDED)
            && name == "addValidBlock"
            && desc == format!("({BLOCK_DESC})V")
            && arity == 1
        {
            if fabric_type_targeted || extended_targeted || be_targeted || be_clinit_hidden {
                return self.count_entity_call(r);
            }
            self.backend.host_calls += 1;
            return Err(Fail::Throw {
                class: "java/lang/AssertionError".into(),
                message: Some("Implemented in Mixin".into()),
            });
        }

        // P2-2: Any other unmodeled method on a tracked `BlockEntityType` / `ExtendedBlockEntityType`
        // counts directly instead of falling through to `StdHost`.
        self.count_entity_call(r)
    }

    // The constructor audit allows a subset. For a vanilla type we also
    // need the pinned Fabric Mixin that installs the mutable set and the
    // method itself to be present in the settled selection.
    pub(super) fn fabric_valid_blocks_known(&mut self, env: &mut JNIEnv) -> bool {
        let host = self.backend.host();
        owner_known(env, OWNER)
            && host.entity_mixins(OWNER).is_some_and(|edits| {
                edits.iter().any(|edit| {
                    edit.summary.mixin.replace('/', ".")
                        == "net.fabricmc.fabric.mixin.object.builder.BlockEntityTypeMixin"
                })
            })
            && verified_block_entity_init_mixins(env, self.session_id, host)
    }

    fn build_fabric_block_entity<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        r: &MethodRef,
        recv: &JObject,
        builder_kind: u8,
    ) -> Result<Option<Produced<'l>>, Fail> {
        if self.mixin_targeted(env, &[EXTENDED])?
            || !owner_known(env, EXTENDED)
            || self.backend.host().entity_owner_hooked(EXTENDED)
        {
            return self.count_entity_call(r);
        }
        let be_targeted = self.mixin_targeted(env, &[OWNER])?;
        let be_clinit_hidden =
            !owner_known(env, OWNER) || self.backend.host().entity_owner_hooked(OWNER);
        if (be_targeted || be_clinit_hidden)
            && !verified_block_entity_init_mixins(env, self.session_id, self.backend.host())
        {
            return self.count_entity_call(r);
        }
        let factory = env.get_field(recv, "factory", FACTORY_DESC)?.l()?;
        if factory.is_null() {
            self.backend.host_calls += 1;
            return Err(npe_none(env));
        }
        let blocks_set = env.get_field(recv, "blocks", "Ljava/util/Set;")?.l()?;
        if blocks_set.is_null() {
            return Err(Fail::Refuse(
                "block entity builder lost its block set".into(),
            ));
        }
        let can_cmd = env
            .get_field(recv, "canPotentiallyExecuteCommands", "Ljava/lang/Boolean;")?
            .l()?;
        let can_cmd_value = if can_cmd.is_null() {
            None
        } else {
            Some(env.call_method(&can_cmd, "booleanValue", "()Z", &[])?.z()?)
        };
        if self.registry_initialization == Some(true)
            && self
                .facts
                .class("net/minecraft/core/Holder$Reference")
                .is_some()
        {
            self.require_initialized("net/minecraft/core/Holder$Reference")?;
        }
        self.backend.host_calls += 1;
        Ok(Some(Produced::EntityData(entity_data::Call::BlockEntity(
            Call::Build {
                factory,
                blocks_set,
                can_cmd,
                can_cmd_value,
                uncertain_op: builder_kind == KIND_BUILDER_UNCERTAIN_OP,
                count_super_init: be_targeted || be_clinit_hidden,
                session: self.session_id,
            },
        ))))
    }

    /// The verified registry-sync window permits the constructor to create
    /// an intrusive holder. A subsequent registration owns the product even
    /// when no constructor holder was proved. Reuse the pending reference
    /// if encoding required a class initializer and the bridge retries.
    fn install_block_entity_holder(
        &mut self,
        env: &mut JNIEnv,
        product: &Value,
        id: i64,
        receiver: &JObject,
        pending: &mut Option<Value>,
    ) -> Result<bool, Fail> {
        if self.registry_initialization != Some(true) {
            return Ok(false);
        }
        if pending.is_none() {
            let window = self
                .ledger
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .registry_window();
            *pending = self.backend.host().begin_block_entity(product, window);
        }
        let Some(reference) = pending.as_ref() else {
            return Ok(false);
        };
        // 26.3 BlockEntityType.<init> bci 4..27. MappedRegistry owns the
        // pending pair by identity even before a registry key exists.
        self.pin_for_session(env, id, receiver)?;
        let holder = self.encode_value(env, reference.clone(), HOLDER)?;
        env.set_field(
            receiver,
            "builtInRegistryHolder",
            HOLDER,
            JValue::Object(&holder),
        )?;
        Ok(true)
    }

    pub(super) fn block_entity_fields(
        &mut self,
        env: &mut JNIEnv,
        product: &Value,
        receiver: &JObject,
        factory: &JObject,
        blocks: &JObject,
    ) -> Result<(), Fail> {
        if self.registry_initialization != Some(true)
            || !self.supports_transfer_api()
            || factory.is_null()
            || blocks.is_null()
            || !self.is_instance_of(env, factory, &SUPPLIER[1..SUPPLIER.len() - 1])?
            || !env
                .call_static_method(
                    "decaf/rt/fabric/BlockEntityBuilders",
                    "constructorProduct",
                    "(Ljava/lang/Object;Ljava/lang/Object;)Z",
                    &[JValue::Object(receiver), JValue::Object(blocks)],
                )?
                .z()?
        {
            return Ok(());
        }
        let Some(id) = self
            .handles
            .id(product)
            .filter(|id| self.handles.java_origin(*id))
        else {
            return Ok(());
        };
        if !self.install_block_entity_holder(env, product, id, receiver, &mut None)? {
            return Ok(());
        }
        env.set_field(receiver, "factory", SUPPLIER, JValue::Object(factory))?;
        env.set_field(
            receiver,
            "validBlocks",
            "Ljava/util/Set;",
            JValue::Object(blocks),
        )?;
        self.handles.mark_record(id, KIND_LOADER_PRODUCT);
        Ok(())
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::facts::Facts;
    use crate::vm::{Vm, VmConfig};
    use horizon_native_java::StdHost;
    use std::path::{Path, PathBuf};
    use std::process::Command;

    pub(in super::super) fn pinned_vm_for_test(
        test_path: &str,
        probe: Option<(&str, &str)>,
    ) -> Option<(Vm, PathBuf)> {
        if std::env::var_os("DECAF_BRIDGE_TEST_CHILD").is_none() {
            let output = Command::new(std::env::current_exe().unwrap())
                .args(["--exact", test_path, "--include-ignored", "--nocapture"])
                .env("DECAF_BRIDGE_TEST_CHILD", "1")
                .output()
                .unwrap();
            let stdout = String::from_utf8_lossy(&output.stdout);
            assert!(
                output.status.success() && stdout.contains("1 passed"),
                "{stdout}\n{}",
                String::from_utf8_lossy(&output.stderr)
            );
            return None;
        }
        let shims = PathBuf::from(
            std::env::var_os("DECAF_MODMETA_SHIMS").expect("set DECAF_MODMETA_SHIMS"),
        );
        let libs = std::env::var_os("DECAF_SCAN_LIBS_CP").expect("set DECAF_SCAN_LIBS_CP");
        let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
        let scratch = crate_dir.join("../../scratch");
        std::fs::create_dir_all(&scratch).unwrap();
        let output = tempfile::Builder::new()
            .prefix("w2g-bridge-test-")
            .tempdir_in(&scratch)
            .unwrap();
        let out = output.path().to_owned();

        fn collect_java(dir: &Path, acc: &mut Vec<PathBuf>) {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    if path.ends_with("mixin/impl") || path.ends_with("logging/impl") {
                        continue;
                    }
                    collect_java(&path, acc);
                } else if path.extension().is_some_and(|ext| ext == "java") {
                    acc.push(path);
                }
            }
        }
        let mut sources = Vec::new();
        collect_java(&crate_dir.join("java/decaf/rt"), &mut sources);
        if let Some((rel, code)) = probe {
            let src_path = out.join(rel);
            if let Some(parent) = src_path.parent() {
                std::fs::create_dir_all(parent).unwrap();
            }
            std::fs::write(&src_path, code).unwrap();
            sources.push(src_path);
        }
        let compile_cp = std::env::join_paths(
            std::iter::once(shims.join("shims.jar")).chain(std::env::split_paths(&libs)),
        )
        .unwrap();
        let mut javac = Command::new("javac");
        javac
            .arg("--release")
            .arg("25")
            .arg("-d")
            .arg(&out)
            .arg("-cp")
            .arg(&compile_cp);
        for src in &sources {
            javac.arg(src);
        }
        assert!(
            javac.status().unwrap().success(),
            "javac failed for {test_path}"
        );

        let mut cp = vec![out.clone(), shims.join("shims.jar")];
        cp.extend(std::env::split_paths(&libs));
        let cp_joined = std::env::join_paths(cp).unwrap();
        let mut config = VmConfig::from_env(cp_joined.to_str().unwrap()).unwrap();
        config
            .options
            .push("--enable-native-access=ALL-UNNAMED".into());
        Some((Vm::create(&config).unwrap(), output.keep()))
    }

    #[test]
    fn audited_block_entity_mixins_and_owners_are_well_formed() {
        assert!(is_owner(OWNER));
        assert!(is_owner(FABRIC_BUILDER));
        assert!(is_owner(FABRIC_TYPE));
        assert!(is_owner(EXTENDED));
        assert!(!is_owner("net/minecraft/world/entity/EntityType"));
        assert_eq!(ENTITY_TYPE_BUILDER_MIXIN_SHA256.len(), 64);
        assert!(
            ENTITY_TYPE_BUILDER_MIXIN_SHA256
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        );
        for &(cls, sha) in AUDITED_BLOCK_ENTITY_INIT_MIXINS
            .iter()
            .chain(AUDITED_BLOCK_ENTITY_PLUGINS.iter())
            .chain(AUDITED_CATEGORY_PLUGINS.iter())
            .chain(AUDITED_CANCELLERS.iter())
            .chain(AUDITED_ERROR_HANDLERS.iter().flat_map(|(_, pins)| *pins))
        {
            assert!(cls.contains('.'), "expected dotted class: {cls}");
            assert_eq!(sha.len(), 64, "bad sha256 length for {cls}");
            assert!(
                sha.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')),
                "non-hex sha256 for {cls}"
            );
        }
        for &(ext, helpers) in AUDITED_EXTENSIONS {
            assert!(
                AUDITED_EXTENSION_PINS.iter().any(|&(cls, _)| cls == ext),
                "missing pin for extension {ext}"
            );
            for &helper in helpers {
                assert!(
                    AUDITED_EXTENSION_PINS.iter().any(|&(cls, _)| cls == helper),
                    "missing pin for helper {helper}"
                );
            }
        }
        for &(cls, shas) in AUDITED_EXTENSION_PINS {
            assert!(!shas.is_empty(), "empty pin list for {cls}");
            for &sha in shas {
                assert_eq!(sha.len(), 64, "bad sha256 length for {cls}");
                assert!(
                    sha.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')),
                    "non-hex sha256 for {cls}"
                );
            }
        }
    }

    #[test]
    fn one_vote_covers_a_pair_only_when_every_live_fact_agrees() {
        use horizon_native_java::entity_builder::KEY_PAIR;
        // The plugin that votes is pinned with the others.
        assert!(
            AUDITED_HELPER_PLUGINS
                .iter()
                .any(|&(name, _)| name == "org.embeddedt.modernfix.core.ModernFixMixinPlugin")
        );
        let (debugify, pins) = AUDITED_ERROR_HANDLERS[0];
        let valid = || VoteAudit {
            config_sha256: Some(KEY_PAIR.config.1.into()),
            packages_bare: true,
            one_config: true,
            handlers: vec![(
                debugify.into(),
                pins.iter()
                    .map(|&(class, sha256)| (class.into(), Some(sha256.into())))
                    .collect(),
            )],
        };
        let shared = |audit: &VoteAudit| vote_shared(&KEY_PAIR, audit, |_| true);
        assert!(shared(&valid()));
        assert!(shared(&VoteAudit {
            handlers: Vec::new(),
            ..valid()
        }));
        // An edited class of the handler. Each one counts.
        for &(edited, _) in pins {
            assert!(!vote_shared(&KEY_PAIR, &valid(), |class| class != edited));
        }
        for mutate in [
            (|audit: &mut VoteAudit| audit.config_sha256 = None) as fn(&mut VoteAudit),
            |audit| audit.config_sha256 = Some("0".repeat(64)),
            |audit| audit.packages_bare = false,
            |audit| audit.one_config = false,
            |audit| audit.handlers[0].1[0].1 = None,
            |audit| audit.handlers[0].1[1].1 = Some("0".repeat(64)),
            |audit| {
                audit.handlers[0].1.pop();
            },
            // An unknown handler beside the audited one, and one with that one's files.
            |audit| audit.handlers.push(("evil.Handler".into(), Vec::new())),
            |audit| audit.handlers[0].0 = "evil.Handler".into(),
        ] {
            let mut audit = valid();
            mutate(&mut audit);
            assert!(!shared(&audit));
        }
    }

    #[test]
    fn p1_1_mixin_verification_rejects_unvisited_refmap_plugin_and_extensions() {
        let valid_snapshot = || MixinAuditSnapshot {
            membership_mismatch: false,
            unvisited_count: 0,
            reselected: false,
            weaver_started: true,
            weaver_failure_is_null: true,
            configs_incomplete: false,
            entries: vec![MixinAuditEntry {
                mixin_dotted: AUDITED_BLOCK_ENTITY_INIT_MIXINS[3].0.into(),
                possible_targets: vec![OWNER.into()],
                declaring_configs: vec![DeclaringConfigAudit {
                    refmap_is_default: true,
                    plugin: Some(PluginAudit {
                        class_name: AUDITED_BLOCK_ENTITY_PLUGINS[0].0.into(),
                        loader_matches: true,
                        actual_sha256: Some(AUDITED_BLOCK_ENTITY_PLUGINS[0].1.into()),
                    }),
                }],
                actual_sha256: Some(AUDITED_BLOCK_ENTITY_INIT_MIXINS[3].1.into()),
            }],
            extensions: vec![
                ExtensionAudit {
                    class_name: SQUARED_CANCEL.into(),
                    loader_matches: true,
                    actual_sha256: Some(AUDITED_EXTENSION_PINS[0].1[0].into()),
                    helper_shas: vec![
                        (
                            "com.bawnorton.mixinsquared.canceller.MixinCancellerRegistrar".into(),
                            Some(AUDITED_EXTENSION_PINS[1].1[0].into()),
                        ),
                        (
                            "com.bawnorton.mixinsquared.reflection.TargetClassContextExtension"
                                .into(),
                            Some(AUDITED_EXTENSION_PINS[5].1[0].into()),
                        ),
                        (
                            "com.bawnorton.mixinsquared.reflection.FieldReference".into(),
                            Some(AUDITED_EXTENSION_PINS[6].1[0].into()),
                        ),
                    ],
                    cancellers: vec![CancellerAudit {
                        class_name: AUDITED_CANCELLERS[0].0.into(),
                        loader_matches: true,
                        actual_sha256: Some(AUDITED_CANCELLERS[0].1.into()),
                    }],
                    adjusters_empty: true,
                    constraints_package: None,
                },
                ExtensionAudit {
                    class_name: MIXIN_CONSTRAINTS.into(),
                    loader_matches: true,
                    actual_sha256: Some(
                        AUDITED_EXTENSION_PINS
                            .iter()
                            .find(|&&(c, _)| c == MIXIN_CONSTRAINTS)
                            .unwrap()
                            .1[0]
                            .into(),
                    ),
                    helper_shas: vec![(
                        "com.moulberry.mixinconstraints.util.MixinHacks".into(),
                        Some(
                            AUDITED_EXTENSION_PINS
                                .iter()
                                .find(|&&(c, _)| {
                                    c == "com.moulberry.mixinconstraints.util.MixinHacks"
                                })
                                .unwrap()
                                .1[0]
                                .into(),
                        ),
                    )],
                    cancellers: Vec::new(),
                    adjusters_empty: true,
                    constraints_package: Some("com.example.unrelated.mixin".into()),
                },
            ],
        };

        // The union includes even filtered declarations.
        assert!(verify_mixin_audit_snapshot(
            &valid_snapshot(),
            OWNER,
            AUDITED_BLOCK_ENTITY_INIT_MIXINS,
            AUDITED_BLOCK_ENTITY_PLUGINS,
        ));

        // 1. Late unvisited Mixin configs (`Mixins.getUnvisitedCount() > 0`) rejected!
        let mut s = valid_snapshot();
        s.unvisited_count = 1;
        assert!(!verify_mixin_audit_snapshot(
            &s,
            OWNER,
            AUDITED_BLOCK_ENTITY_INIT_MIXINS,
            AUDITED_BLOCK_ENTITY_PLUGINS,
        ));

        // 2. Non-default refmap rejected!
        let mut s = valid_snapshot();
        s.entries[0].declaring_configs[0].refmap_is_default = false;
        assert!(!verify_mixin_audit_snapshot(
            &s,
            OWNER,
            AUDITED_BLOCK_ENTITY_INIT_MIXINS,
            AUDITED_BLOCK_ENTITY_PLUGINS,
        ));

        // 3. Dynamic plugin `getMixins()` (no declaring config) rejected!
        let mut s = valid_snapshot();
        s.entries[0].declaring_configs.clear();
        assert!(!verify_mixin_audit_snapshot(
            &s,
            OWNER,
            AUDITED_BLOCK_ENTITY_INIT_MIXINS,
            AUDITED_BLOCK_ENTITY_PLUGINS,
        ));

        // 4. Unverified `IMixinConfigPlugin` (unknown class OR mutated SHA) rejected!
        let mut s = valid_snapshot();
        s.entries[0].declaring_configs[0].plugin = Some(PluginAudit {
            class_name: "evil.MutatingMixinPlugin".into(),
            loader_matches: true,
            actual_sha256: Some(AUDITED_BLOCK_ENTITY_PLUGINS[0].1.into()),
        });
        assert!(!verify_mixin_audit_snapshot(
            &s,
            OWNER,
            AUDITED_BLOCK_ENTITY_INIT_MIXINS,
            AUDITED_BLOCK_ENTITY_PLUGINS,
        ));
        let mut s = valid_snapshot();
        s.entries[0].declaring_configs[0]
            .plugin
            .as_mut()
            .unwrap()
            .actual_sha256 = Some("0".repeat(64));
        assert!(!verify_mixin_audit_snapshot(
            &s,
            OWNER,
            AUDITED_BLOCK_ENTITY_INIT_MIXINS,
            AUDITED_BLOCK_ENTITY_PLUGINS,
        ));

        // 5. Unknown active `IExtension` rejected!
        let mut s = valid_snapshot();
        s.extensions.push(ExtensionAudit {
            class_name: "evil.CustomMixinExtension".into(),
            loader_matches: true,
            actual_sha256: Some("0".repeat(64)),
            helper_shas: Vec::new(),
            cancellers: Vec::new(),
            adjusters_empty: true,
            constraints_package: None,
        });
        assert!(!verify_mixin_audit_snapshot(
            &s,
            OWNER,
            AUDITED_BLOCK_ENTITY_INIT_MIXINS,
            AUDITED_BLOCK_ENTITY_PLUGINS,
        ));

        // 6. Foreign MixinSquared canceller rejected!
        let mut s = valid_snapshot();
        s.extensions[0].cancellers.push(CancellerAudit {
            class_name: "evil.BlockEntityCanceller".into(),
            loader_matches: true,
            actual_sha256: Some("0".repeat(64)),
        });
        assert!(!verify_mixin_audit_snapshot(
            &s,
            OWNER,
            AUDITED_BLOCK_ENTITY_INIT_MIXINS,
            AUDITED_BLOCK_ENTITY_PLUGINS,
        ));

        // 7. Non-empty MixinSquared annotation adjuster rejected!
        let mut s = valid_snapshot();
        s.extensions.push(ExtensionAudit {
            class_name: SQUARED_ADJUST.into(),
            loader_matches: true,
            actual_sha256: Some(AUDITED_EXTENSION_PINS[2].1[0].into()),
            helper_shas: AUDITED_EXTENSIONS[1]
                .1
                .iter()
                .map(|&h| {
                    let sha = AUDITED_EXTENSION_PINS
                        .iter()
                        .find(|&&(c, _)| c == h)
                        .unwrap()
                        .1[0];
                    (h.to_owned(), Some(sha.to_owned()))
                })
                .collect(),
            cancellers: Vec::new(),
            adjusters_empty: false,
            constraints_package: None,
        });
        assert!(!verify_mixin_audit_snapshot(
            &s,
            OWNER,
            AUDITED_BLOCK_ENTITY_INIT_MIXINS,
            AUDITED_BLOCK_ENTITY_PLUGINS,
        ));

        // 8. Overlapping `mixinconstraints` package covering an audited mixin rejected!
        let mut s = valid_snapshot();
        s.extensions[1].constraints_package = Some("snownee.kiwi.mixin".into());
        assert!(!verify_mixin_audit_snapshot(
            &s,
            OWNER,
            AUDITED_BLOCK_ENTITY_INIT_MIXINS,
            AUDITED_BLOCK_ENTITY_PLUGINS,
        ));

        // 9. Incomplete / reselected / self-targeting rejected!
        for mutate in [
            (|s: &mut MixinAuditSnapshot| s.membership_mismatch = true)
                as fn(&mut MixinAuditSnapshot),
            |s| s.reselected = true,
            |s| s.configs_incomplete = true,
            |s| {
                s.entries.push(MixinAuditEntry {
                    mixin_dotted: "other.SelfTargetMixin".into(),
                    possible_targets: vec![AUDITED_BLOCK_ENTITY_PLUGINS[0].0.replace('.', "/")],
                    declaring_configs: Vec::new(),
                    actual_sha256: None,
                })
            },
        ] {
            let mut s = valid_snapshot();
            mutate(&mut s);
            assert!(!verify_mixin_audit_snapshot(
                &s,
                OWNER,
                AUDITED_BLOCK_ENTITY_INIT_MIXINS,
                AUDITED_BLOCK_ENTITY_PLUGINS,
            ));
        }
    }

    #[test]
    #[ignore = "requires pinned Fabric DECAF_MODMETA_SHIMS and DECAF_SCAN_LIBS_CP"]
    fn block_entity_field_rechecks_selection_before_reusing_a_root() {
        use horizon_native_java::{GameMixins, Selection};

        let probe = (
            "testprobe/StaticRead.java",
            r#"package testprobe;
import decaf.rt.Bridge;
import decaf.rt.Placeholders;
import java.lang.ref.WeakReference;
public final class StaticRead {
    private static WeakReference<Object> original;
    public static void check(int route, boolean exact) {
        System.gc();
        Object boxed = Bridge.getStatic(route);
        Object lane = Bridge.object0(route, 0L);
        if (original == null) original = new WeakReference<>(boxed);
        Object root = original.get();
        if (root == null) throw new AssertionError("lost static root");
        for (Object value : new Object[]{boxed, lane}) {
            if ((value == root) != exact || Placeholders.isPlaceholder(value) == exact)
                throw new AssertionError("wrong field result for exact=" + exact);
        }
    }
}"#,
        );
        let Some((vm, out)) = pinned_vm_for_test(
            "bridge::block_entities::tests::block_entity_field_rechecks_selection_before_reusing_a_root",
            Some(probe),
        ) else {
            return;
        };
        let shims = PathBuf::from(std::env::var_os("DECAF_MODMETA_SHIMS").unwrap());
        let mut attachment = vm.attach().unwrap();
        // SAFETY: JNI references stay within this attachment.
        let mut env = unsafe { attachment.raw_env() };
        crate::sandbox::register(&mut env).unwrap();
        super::super::scope(&mut env, |env| {
            let facts = Facts::read(shims.join("facts.txt").to_str().unwrap())?;
            let _session = install(State::try_new(StdHost::with_counted_history(), facts)?);
            let desc = format!("L{OWNER};");
            let route = with(|s| {
                s.routes
                    .static_field(BLOCK_ENTITY_TYPES, "CHEST", &desc)
                    .unwrap()
            });
            let mut incomplete = Selection::default();
            incomplete.mark_incomplete(&[BLOCK_ENTITY_TYPES.to_owned()].into());
            for (selection, exact, counts) in [
                (GameMixins::Absent, true, 0),
                (GameMixins::Pending, false, 2),
                (GameMixins::Selected(incomplete.into()), false, 4),
                (GameMixins::Selected(Default::default()), true, 4),
            ] {
                with(|s| s.backend.host().install_game_mixins(selection));
                collection_point()?;
                env.call_static_method(
                    "testprobe/StaticRead",
                    "check",
                    "(IZ)V",
                    &[JValue::Int(route), JValue::Bool(exact.into())],
                )
                .map_err(|_| crate::java_error(env))?;
                assert_eq!(with(|s| s.backend.host().unknown_host_call_count()), counts);
            }
            Ok(())
        })
        .unwrap();
        attachment.detach().unwrap();
        // SAFETY: session has closed and attachment detached.
        unsafe { vm.destroy() }.unwrap();
        std::fs::remove_dir_all(out).unwrap();
    }

    #[test]
    #[ignore = "requires pinned Fabric DECAF_MODMETA_SHIMS and DECAF_SCAN_LIBS_CP"]
    fn fabric_block_entity_builder_exact_snapshots_nulls_taint_mixins_and_registry() {
        let probe = (
            "testprobe/BeProbe.java",
            r#"
package testprobe;
import net.fabricmc.fabric.api.object.builder.v1.block.entity.FabricBlockEntityTypeBuilder;
import net.minecraft.world.level.block.entity.BlockEntity;
import net.minecraft.world.level.block.entity.BlockEntityType;
public final class BeProbe {
    public static int factoryCalls;
    public static FabricBlockEntityTypeBuilder.Factory<BlockEntity> factory() {
        return (pos, state) -> {
            factoryCalls++;
            return null;
        };
    }
    public static BlockEntityType.BlockEntitySupplier<BlockEntity> supplier() {
        return (pos, state) -> null;
    }
    public static final class Custom extends BlockEntityType<BlockEntity> {
        public Custom(BlockEntityType.BlockEntitySupplier<BlockEntity> factory,
                java.util.Set<net.minecraft.world.level.block.Block> blocks) {
            super(factory, blocks);
        }
    }
}
"#,
        );
        let Some((vm, out)) = pinned_vm_for_test(
            "bridge::block_entities::tests::fabric_block_entity_builder_exact_snapshots_nulls_taint_mixins_and_registry",
            Some(probe),
        ) else {
            return;
        };
        let shims = PathBuf::from(std::env::var_os("DECAF_MODMETA_SHIMS").unwrap());
        let mut attachment = vm.attach().unwrap();
        // SAFETY: JNI references stay within this attachment.
        let mut env = unsafe { attachment.raw_env() };
        crate::sandbox::register(&mut env).unwrap();
        super::super::scope(&mut env, |env| {
            let facts = Facts::read(shims.join("facts.txt").to_str().unwrap())?;
            let _session = install(State::try_new(
                StdHost::with_counted_history().with_real_fabric_selection(),
                facts,
            )?);
            // Model the verified main phase for the positive holder assertions.
            with(|s| {
                s.install_registry_sync(true);
                s.set_registry_initialization(true);
            });

            let factory = env
                .call_static_method(
                    "testprobe/BeProbe",
                    "factory",
                    format!("(){FACTORY_DESC}"),
                    &[],
                )
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            let stone = env
                .call_static_method(
                    "net/minecraft/world/level/block/Blocks",
                    "$decaf$get$STONE",
                    format!("(){BLOCK_DESC}"),
                    &[],
                )
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            let dirt = env
                .call_static_method(
                    "net/minecraft/world/level/block/Blocks",
                    "$decaf$get$DIRT",
                    format!("(){BLOCK_DESC}"),
                    &[],
                )
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            let oak = env
                .call_static_method(
                    "net/minecraft/world/level/block/Blocks",
                    "$decaf$get$OAK_PLANKS",
                    format!("(){BLOCK_DESC}"),
                    &[],
                )
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            let stone_state = env
                .call_method(&stone, "defaultBlockState", format!("(){BLOCK_STATE_DESC}"), &[])
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            let dirt_state = env
                .call_method(&dirt, "defaultBlockState", format!("(){BLOCK_STATE_DESC}"), &[])
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            let block_cls = env.find_class(BLOCK).map_err(|_| crate::java_error(env))?;
            let empty_blocks = env
                .new_object_array(0, &block_cls, JObject::null())
                .map_err(|_| crate::java_error(env))?;
            let one_stone = env
                .new_object_array(1, &block_cls, &stone)
                .map_err(|_| crate::java_error(env))?;

            let create_sig = format!("({FACTORY_DESC}[{BLOCK_DESC})L{FABRIC_BUILDER};");
            let add_block_sig = format!("({BLOCK_DESC})L{FABRIC_BUILDER};");
            let add_coll_sig = format!("(Ljava/util/Collection;)L{FABRIC_BUILDER};");
            let can_cmd_sig = format!("(Z)L{FABRIC_BUILDER};");
            let build_sig = format!("()L{OWNER};");
            let build_type_sig = format!("(Lcom/mojang/datafixers/types/Type;)L{OWNER};");

            // 1. `create(factory, null)` throws exact NPE(`<local3>`) with 0 unknown host calls (P1-9).
            assert!(
                env.call_static_method(
                    FABRIC_BUILDER,
                    "create",
                    &create_sig,
                    &[JValue::Object(&factory), JValue::Object(&JObject::null())],
                )
                .is_err()
            );
            let err = crate::java_error(env);
            assert!(
                err.contains("NullPointerException") && err.contains("\"<local3>\" is null"),
                "{err}"
            );

            // 2. `create(null, blocks).build()` throws NPE with null message (`None`, NOT `"null"`, P1-9).
            let missing_factory = env
                .call_static_method(
                    FABRIC_BUILDER,
                    "create",
                    &create_sig,
                    &[JValue::Object(&JObject::null()), JValue::Object(&empty_blocks)],
                )
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            assert!(env.call_method(&missing_factory, "build", &build_sig, &[]).is_err());
            let exc = env.exception_occurred().unwrap();
            env.exception_clear().unwrap();
            let exc_cls = env.get_object_class(&exc).unwrap();
            let exc_name: JString = env
                .call_method(&exc_cls, "getName", "()Ljava/lang/String;", &[])
                .unwrap()
                .l()
                .unwrap()
                .into();
            assert_eq!(String::from(env.get_string(&exc_name).unwrap()), "java.lang.NullPointerException");
            let exc_msg = env
                .call_method(&exc, "getMessage", "()Ljava/lang/String;", &[])
                .unwrap()
                .l()
                .unwrap();
            assert!(exc_msg.is_null(), "expected null NPE message on build() with null factory");

            // 3. Independent snapshots across multiple `build()` / `build(Type)` calls.
            let builder = env
                .call_static_method(
                    FABRIC_BUILDER,
                    "create",
                    &create_sig,
                    &[JValue::Object(&factory), JValue::Object(&one_stone)],
                )
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            let oak_list = env
                .call_static_method(
                    "java/util/List",
                    "of",
                    "(Ljava/lang/Object;)Ljava/util/List;",
                    &[JValue::Object(&oak)],
                )
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            let same = env
                .call_method(&builder, "addBlocks", &add_coll_sig, &[JValue::Object(&oak_list)])
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            assert!(env.is_same_object(&same, &builder).unwrap());
            let _ = env
                .call_method(&builder, "canPotentiallyExecuteCommands", &can_cmd_sig, &[JValue::Bool(1)])
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            let first = env
                .call_method(&builder, "build", &build_sig, &[])
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;

            let _ = env
                .call_method(&builder, "addBlock", &add_block_sig, &[JValue::Object(&dirt)])
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            let _ = env
                .call_method(&builder, "canPotentiallyExecuteCommands", &can_cmd_sig, &[JValue::Bool(0)])
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            let second = env
                .call_method(
                    &builder,
                    "build",
                    &build_type_sig,
                    &[JValue::Object(&JObject::null())],
                )
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;

            assert!(!env.is_same_object(&first, &second).unwrap());
            // P1-5: `Call::Build` populates `product.factory` wrapping the mod's Factory!
            let built_factory = env.get_field(&first, "factory", SUPPLIER).unwrap().l().unwrap();
            assert!(!built_factory.is_null(), "Call::Build must populate product.factory");
            let _ = env
                .call_method(
                    &built_factory,
                    "create",
                    format!("(L{BLOCK_POS};{BLOCK_STATE_DESC})L{BLOCK_ENTITY};"),
                    &[JValue::Object(&JObject::null()), JValue::Object(&stone_state)],
                )
                .map_err(|_| crate::java_error(env))?;
            let calls = env
                .get_static_field("testprobe/BeProbe", "factoryCalls", "I")
                .unwrap()
                .i()
                .unwrap();
            assert_eq!(calls, 1, "product.factory must delegate to builder factory");
            let built_holder = env
                .call_method(&first, "builtInRegistryHolder", format!("(){HOLDER}"), &[])
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            assert!(!built_holder.is_null());

            assert!(env.call_method(&first, "onlyOpCanSetNbt", "()Z", &[]).unwrap().z().unwrap());
            assert!(!env.call_method(&second, "onlyOpCanSetNbt", "()Z", &[]).unwrap().z().unwrap());

            let is_valid_sig = format!("({BLOCK_STATE_DESC})Z");
            assert!(
                env.call_method(&first, "isValid", &is_valid_sig, &[JValue::Object(&stone_state)])
                    .unwrap()
                    .z()
                    .unwrap()
            );
            assert!(
                !env.call_method(&first, "isValid", &is_valid_sig, &[JValue::Object(&dirt_state)])
                    .unwrap()
                    .z()
                    .unwrap()
            );
            assert!(
                env.call_method(&second, "isValid", &is_valid_sig, &[JValue::Object(&dirt_state)])
                    .unwrap()
                    .z()
                    .unwrap()
            );

            // 4. `isValid(null)` throws NPE; P1-3: `addValidBlock` when `BlockEntityTypeMixin` is
            //    NOT woven throws `AssertionError("Implemented in Mixin")` and does NOT mutate `first`!
            assert!(
                env.call_method(&first, "isValid", &is_valid_sig, &[JValue::Object(&JObject::null())])
                    .is_err()
            );
            assert!(crate::java_error(env).contains("NullPointerException"));
            let add_valid_sig = format!("({BLOCK_DESC})V");
            assert!(
                env.call_method(&first, "addValidBlock", &add_valid_sig, &[JValue::Object(&dirt)])
                    .is_err()
            );
            let err = crate::java_error(env);
            assert!(
                err.contains("AssertionError") && err.contains("Implemented in Mixin"),
                "expected AssertionError(Implemented in Mixin) when BlockEntityTypeMixin absent: {err}"
            );
            assert!(
                !env.call_method(&first, "isValid", &is_valid_sig, &[JValue::Object(&dirt_state)])
                    .unwrap()
                    .z()
                    .unwrap(),
                "addValidBlock must not silently mutate when Mixin is absent"
            );

            // 4b. P1-5: Direct `new BlockEntityType(supplier, set)` and
            //     `new ExtendedBlockEntityType(supplier, hashSet, null)` initialize
            //     `builtInRegistryHolder`, alias the caller's set, and count on a `null` set.
            let supplier = env
                .call_static_method("testprobe/BeProbe", "supplier", format!("(){SUPPLIER}"), &[])
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            let caller_set = env
                .new_object("java/util/HashSet", "()V", &[])
                .map_err(|_| crate::java_error(env))?;
            let _ = env
                .call_method(&caller_set, "add", "(Ljava/lang/Object;)Z", &[JValue::Object(&stone)])
                .map_err(|_| crate::java_error(env))?;
            let direct = env
                .new_object(
                    EXTENDED,
                    EXTENDED_INIT_DESC,
                    &[
                        JValue::Object(&supplier),
                        JValue::Object(&caller_set),
                        JValue::Object(&JObject::null()),
                    ],
                )
                .map_err(|_| crate::java_error(env))?;
            let direct_holder = env
                .call_method(&direct, "builtInRegistryHolder", format!("(){HOLDER}"), &[])
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            assert!(!direct_holder.is_null(), "direct ExtendedBlockEntityType must initialize builtInRegistryHolder");
            assert!(
                !env.call_method(&direct, "isValid", &is_valid_sig, &[JValue::Object(&dirt_state)])
                    .unwrap()
                    .z()
                    .unwrap()
            );
            // Mutate caller's HashSet AFTER `<init>`: must be visible via `isValid` (no detached copy)!
            let _ = env
                .call_method(&caller_set, "add", "(Ljava/lang/Object;)Z", &[JValue::Object(&dirt)])
                .map_err(|_| crate::java_error(env))?;
            assert!(
                env.call_method(&direct, "isValid", &is_valid_sig, &[JValue::Object(&dirt_state)])
                    .unwrap()
                    .z()
                    .unwrap(),
                "direct ExtendedBlockEntityType must alias caller HashSet"
            );
            assert!(
                !env.call_method(&direct, "onlyOpCanSetNbt", "()Z", &[])
                    .unwrap()
                    .z()
                    .unwrap()
            );
            let before_null_set = with(|s| s.backend.host().unknown_host_call_count());
            assert!(
                env.new_object(
                    OWNER,
                    BE_INIT_DESC,
                    &[JValue::Object(&supplier), JValue::Object(&JObject::null())],
                )
                .is_err(),
                "direct new BlockEntityType(supplier, null) must count"
            );
            let _ = crate::java_error(env);
            assert!(
                env.new_object(
                    EXTENDED,
                    EXTENDED_INIT_DESC,
                    &[
                        JValue::Object(&supplier),
                        JValue::Object(&JObject::null()),
                        JValue::Object(&JObject::null()),
                    ],
                )
                .is_err(),
                "direct ExtendedBlockEntityType(supplier, null, null) must count instead of coercing to empty set"
            );
            let _ = crate::java_error(env);
            assert_eq!(
                with(|s| s.backend.host().unknown_host_call_count()),
                before_null_set + 2
            );

            // 4c. `new BlockEntityType(supplier, Set.of(block))`, as mods without Fabric's
            //     builder write it: exact in the open window, counted for a mod subclass.
            let stone_set = env
                .call_static_method(
                    "java/util/Set",
                    "of",
                    "(Ljava/lang/Object;)Ljava/util/Set;",
                    &[JValue::Object(&stone)],
                )
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            let init = [JValue::Object(&supplier), JValue::Object(&stone_set)];
            let before = with(|s| s.backend.host().unknown_host_call_count());
            let plain = env
                .new_object(OWNER, BE_INIT_DESC, &init)
                .map_err(|_| crate::java_error(env))?;
            let stored = env.get_field(&plain, "validBlocks", "Ljava/util/Set;").unwrap().l().unwrap();
            assert!(env.is_same_object(&stored, &stone_set).unwrap());
            let stored = env.get_field(&plain, "factory", SUPPLIER).unwrap().l().unwrap();
            assert!(env.is_same_object(&stored, &supplier).unwrap());
            for (state, valid) in [(&stone_state, true), (&dirt_state, false)] {
                assert_eq!(
                    env.call_method(&plain, "isValid", &is_valid_sig, &[JValue::Object(state)])
                        .unwrap()
                        .z()
                        .unwrap(),
                    valid
                );
            }
            assert!(!env.call_method(&plain, "onlyOpCanSetNbt", "()Z", &[]).unwrap().z().unwrap());
            let plain_holder = env
                .call_method(&plain, "builtInRegistryHolder", format!("(){HOLDER}"), &[])
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            assert!(!plain_holder.is_null());
            assert_eq!(with(|s| s.backend.host().unknown_host_call_count()), before);
            assert!(env.new_object("testprobe/BeProbe$Custom", BE_INIT_DESC, &init).is_err());
            let err = crate::java_error(env);
            assert!(err.contains("counted opaque result"), "{err}");
            assert_eq!(with(|s| s.backend.host().unknown_host_call_count()), before + 1);

            // 5. `Registry.register(BuiltInRegistries.BLOCK_ENTITY_TYPE, ...)` preserves identity & records registration.
            let registry = env
                .call_static_method(
                    "net/minecraft/core/registries/BuiltInRegistries",
                    "$decaf$get$BLOCK_ENTITY_TYPE",
                    "()Lnet/minecraft/core/Registry;",
                    &[],
                )
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            let id_str = env.new_string("demo:furnace").unwrap();
            let reg_id = env
                .call_static_method(
                    "net/minecraft/resources/Identifier",
                    "parse",
                    "(Ljava/lang/String;)Lnet/minecraft/resources/Identifier;",
                    &[JValue::Object(&id_str)],
                )
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            let registered = env
                .call_static_method(
                    "net/minecraft/core/Registry",
                    "register",
                    "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/Identifier;Ljava/lang/Object;)Ljava/lang/Object;",
                    &[JValue::Object(&registry), JValue::Object(&reg_id), JValue::Object(&first)],
                )
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            assert!(env.is_same_object(&registered, &first).unwrap());
            with(|s| {
                assert_eq!(s.backend.host().unknown_host_call_count(), 3);
                assert!(s.backend.host().registrations().iter().any(|reg| {
                    reg.registry == "minecraft:block_entity_type" && reg.id == "demo:furnace"
                }));
            });

            // A closed window cannot create new intrusive holders through
            // either constructor path. Reopening it cannot repair an old product.
            with(|s| s.set_registry_initialization(false));
            let closed_build = env.call_method(&builder, "build", &build_sig, &[])
                .and_then(|v| v.l()).map_err(|_| crate::java_error(env))?;
            let closed_direct = env.new_object(
                EXTENDED,
                EXTENDED_INIT_DESC,
                &[
                    JValue::Object(&supplier),
                    JValue::Object(&caller_set),
                    JValue::Object(&JObject::null()),
                ],
            ).map_err(|_| crate::java_error(env))?;
            with(|s| s.set_registry_initialization(true));
            for product in [&closed_build, &closed_direct] {
                let before = with(|s| s.backend.host().unknown_host_call_count());
                assert!(env.call_method(product, "builtInRegistryHolder", format!("(){HOLDER}"), &[]).is_err());
                let err = crate::java_error(env);
                assert!(err.contains("counted opaque result"), "{err}");
                assert_eq!(with(|s| s.backend.host().unknown_host_call_count()), before + 1);
            }

            // 5b. A plain constructor is refused once the registry may be frozen. A client only
            //     knows that main precedes the freeze: the product is usable, but its missing
            //     holder costs a count at construction and at each read.
            with(|s| s.set_registry_initialization(false));
            let before = with(|s| s.backend.host().unknown_host_call_count());
            assert!(env.new_object(OWNER, BE_INIT_DESC, &init).is_err());
            let _ = crate::java_error(env);
            assert_eq!(with(|s| s.backend.host().unknown_host_call_count()), before + 1);
            with(|s| {
                s.install_registry_sync(false);
                s.set_registry_initialization(true);
            });
            assert!(env.new_object(OWNER, BE_INIT_DESC, &init).is_err());
            let _ = crate::java_error(env);
            assert_eq!(with(|s| s.backend.host().unknown_host_call_count()), before + 2);
            with(|s| {
                s.install_delayed_freeze(true);
                s.set_registry_initialization(true);
                // A reviewed client also admits registerSimple there. It proves no holder: the
                // counts below stay.
                assert!(!s.simple_registry_phase());
                s.admit_client_simple_registries();
                assert!(s.simple_registry_phase());
                s.set_registry_initialization(false);
                assert!(!s.simple_registry_phase());
                s.set_registry_initialization(true);
            });
            let client = env
                .new_object(OWNER, BE_INIT_DESC, &init)
                .map_err(|_| crate::java_error(env))?;
            assert_eq!(with(|s| s.backend.host().unknown_host_call_count()), before + 3);
            assert!(
                env.call_method(&client, "isValid", &is_valid_sig, &[JValue::Object(&stone_state)])
                    .unwrap()
                    .z()
                    .unwrap()
            );
            assert!(env.call_method(&client, "builtInRegistryHolder", format!("(){HOLDER}"), &[]).is_err());
            let _ = crate::java_error(env);
            assert_eq!(with(|s| s.backend.host().unknown_host_call_count()), before + 4);
            with(|s| {
                // A new plan withdraws the admission.
                s.install_registry_sync(false);
                s.admit_client_simple_registries();
                s.set_registry_initialization(true);
                assert!(!s.simple_registry_phase());
                s.install_registry_sync(true);
                s.set_registry_initialization(true);
            });

            // 6. `counted_numeric_answered` honesty guard taints `canPotentiallyExecuteCommands(boolean)`.
            with(|s| s.backend.host().mark_counted_numeric_for_test());
            let _ = env
                .call_method(&builder, "canPotentiallyExecuteCommands", &can_cmd_sig, &[JValue::Bool(1)])
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            let tainted = env
                .call_method(&builder, "build", &build_sig, &[])
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            let before = with(|s| s.backend.host().unknown_host_call_count());
            assert!(env.call_method(&tainted, "onlyOpCanSetNbt", "()Z", &[]).is_err());
            let err = crate::java_error(env);
            assert!(err.contains("counted opaque result"), "{err}");
            assert_eq!(with(|s| s.backend.host().unknown_host_call_count()), before + 1);

            // 6b. P1-2: Companion `BlockEntityTypes` Mixin causes `onlyOpCanSetNbt()` on direct
            //     `BlockEntityType` to count, while explicit `ExtendedBlockEntityType` (`first`) still answers.
            let be_types_name = env.new_string(BLOCK_ENTITY_TYPES).unwrap();
            env.call_static_method(
                "decaf/rt/GameMixins",
                "markTargeted",
                "(Ljava/lang/String;)V",
                &[JValue::Object(&be_types_name)],
            )
            .map_err(|_| crate::java_error(env))?;
            let c_bet = with(|s| s.backend.host().unknown_host_call_count());
            assert!(env.call_method(&direct, "onlyOpCanSetNbt", "()Z", &[]).is_err());
            let _ = crate::java_error(env);
            assert_eq!(with(|s| s.backend.host().unknown_host_call_count()), c_bet + 1);
            assert!(env.call_method(&first, "onlyOpCanSetNbt", "()Z", &[]).unwrap().z().unwrap());

            // 7. P1-1 / P1-3: Mixin honesty guard: unverified Mixin targeting `BlockEntityType` causes
            //    `isValid`, `addValidBlock`, and `build()` to count (`Fail::Counted`) — `verified_block_entity_init_mixins`
            //    fails closed without complete Fabric/MixinWeaver proof!
            assert!(!with(|s| verified_block_entity_init_mixins(env, s.session_id, s.backend.host())));
            assert!(!with(|s| verified_entity_builder_mixins(env, s.session_id, s.backend.host())));
            let be_name = env.new_string(OWNER).unwrap();
            env.call_static_method(
                "decaf/rt/GameMixins",
                "markTargeted",
                "(Ljava/lang/String;)V",
                &[JValue::Object(&be_name)],
            )
            .map_err(|_| crate::java_error(env))?;
            let c0 = with(|s| s.backend.host().unknown_host_call_count());
            assert!(env.call_method(&first, "isValid", &is_valid_sig, &[JValue::Object(&stone_state)]).is_err());
            let _ = crate::java_error(env);
            assert_eq!(with(|s| s.backend.host().unknown_host_call_count()), c0 + 1);
            assert!(env.call_method(&first, "addValidBlock", &add_valid_sig, &[JValue::Object(&oak)]).is_err());
            let _ = crate::java_error(env);
            assert_eq!(with(|s| s.backend.host().unknown_host_call_count()), c0 + 2);
            assert!(env.call_method(&builder, "build", &build_sig, &[]).is_err());
            let _ = crate::java_error(env);
            assert_eq!(with(|s| s.backend.host().unknown_host_call_count()), c0 + 3);
            assert!(env.new_object(OWNER, BE_INIT_DESC, &init).is_err());
            let _ = crate::java_error(env);
            assert_eq!(with(|s| s.backend.host().unknown_host_call_count()), c0 + 4);

            // 8. Mixin honesty guard: Mixin targeting `FabricBlockEntityTypeBuilder` causes `create` to count.
            let builder_name = env.new_string(FABRIC_BUILDER).unwrap();
            env.call_static_method(
                "decaf/rt/GameMixins",
                "markTargeted",
                "(Ljava/lang/String;)V",
                &[JValue::Object(&builder_name)],
            )
            .map_err(|_| crate::java_error(env))?;
            let c1 = with(|s| s.backend.host().unknown_host_call_count());
            assert!(
                env.call_static_method(
                    FABRIC_BUILDER,
                    "create",
                    &create_sig,
                    &[JValue::Object(&factory), JValue::Object(&empty_blocks)],
                )
                .is_err()
            );
            let _ = crate::java_error(env);
            assert_eq!(with(|s| s.backend.host().unknown_host_call_count()), c1 + 1);
            Ok(())
        })
        .unwrap();
        attachment.detach().unwrap();
        // SAFETY: session has closed and attachment detached.
        unsafe { vm.destroy() }.unwrap();
        std::fs::remove_dir_all(out).unwrap();
    }
}

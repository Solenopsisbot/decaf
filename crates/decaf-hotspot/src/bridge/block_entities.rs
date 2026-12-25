//! Exact MC 26.3 `BlockEntityType` / `FabricBlockEntityTypeBuilder` / `ExtendedBlockEntityType`
//! builders on HotSpot, plus the server-side `BlockEntityBuilders` parent-constructor hook.
//!
//! * When `BlockEntityBuilders` is active on the server (`fabric`), `FabricBlockEntityTypeBuilder`
//!   and `ExtendedBlockEntityType` are loader-local classes; only `super(factory, blocks)` enters
//!   the shim `BlockEntityType.<init>`, where [`constructor`] + [`State::block_entity_fields`]
//!   retain its count and recover the three verified fields (`builtInRegistryHolder`, `factory`,
//!   `validBlocks`) for the pinned mutable-set product.
//! * When `FabricBlockEntityTypeBuilder` / `ExtendedBlockEntityType` / `BlockEntityType` run via
//!   the pinned shims (e.g. `fabric-client`, or direct `new BlockEntityType(...)`), [`State::block_entity_answer`]
//!   reproduces the exact 26.3 + Fabric API 24.1.15 bytecode:
//!   - Independent `HashSet` block snapshots across repeated `build()` calls on a single builder;
//!   - Exact null-argument `NullPointerException`s (`create(f, null)`, `build()` with `factory == null`,
//!     `addBlocks((Block[]) null)`, `addBlocks((Collection) null)`, `addValidBlock(null)`,
//!     `isValid(null)`);
//!   - Standard JDK collection whitelist on `addBlocks(Collection)` and `BlockEntityType.<init>`
//!     (never invoking arbitrary mod iterators);
//!   - Placeholder refusal on every stored operand;
//!   - `counted_numeric_answered` tainting on `canPotentiallyExecuteCommands(boolean)` so an
//!     unproven boolean read via `onlyOpCanSetNbt()` counts;
//!   - Strict Mixin honesty: any selected Mixin on `FabricBlockEntityTypeBuilder`,
//!     `ExtendedBlockEntityType`, or `FabricBlockEntityType` causes the call to count
//!     (`Fail::Counted`). On `BlockEntityType`, any selected Mixin causes `isValid`,
//!     `addValidBlock`, direct `<init>`, and `super.onlyOpCanSetNbt()` to count; `build()`
//!     proceeds only if every selected Mixin targeting `BlockEntityType` matches its audited
//!     SHA-256 digest and `selectedGameHooks` has no `"?"` / late reselection, and still records
//!     1 count for `BlockEntityType#<init>(BlockEntitySupplier, Set)V` matching `BlockEntityBuilders`.

use super::*;
use horizon_native_java::MethodRef;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

pub(super) const OWNER: &str = "net/minecraft/world/level/block/entity/BlockEntityType";
pub(super) const FABRIC_BUILDER: &str =
    "net/fabricmc/fabric/api/object/builder/v1/block/entity/FabricBlockEntityTypeBuilder";
pub(super) const FABRIC_TYPE: &str =
    "net/fabricmc/fabric/api/object/builder/v1/block/entity/FabricBlockEntityType";
pub(super) const EXTENDED: &str = "net/fabricmc/fabric/impl/object/builder/ExtendedBlockEntityType";
const FACTORY_DESC: &str =
    "Lnet/fabricmc/fabric/api/object/builder/v1/block/entity/FabricBlockEntityTypeBuilder$Factory;";
const SUPPLIER: &str =
    "Lnet/minecraft/world/level/block/entity/BlockEntityType$BlockEntitySupplier;";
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
const KIND_BE_TYPE: u8 = 22;
const KIND_EXTENDED_BE_TYPE: u8 = 23;
const KIND_EXTENDED_BE_TYPE_UNCERTAIN_OP: u8 = 24;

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

type DigestCache = Mutex<HashMap<(u64, String), Option<String>>>;

fn digest_cache() -> &'static DigestCache {
    static CACHE: OnceLock<DigestCache> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn clear_pending_exception(env: &mut JNIEnv) {
    if env.exception_check().unwrap_or(false) {
        let _ = env.exception_clear();
    }
}

/// Safely read a `String[]` from `decaf/rt/fabric/Entrypoints.<method>()`, returning `None` if
/// unavailable, null, or throwing (e.g. non-Fabric unit test VM).
fn read_entrypoint_strings(env: &mut JNIEnv, method: &str) -> Option<Vec<String>> {
    let raw = match env.call_static_method(
        "decaf/rt/fabric/Entrypoints",
        method,
        "()[Ljava/lang/String;",
        &[],
    ) {
        Ok(val) => match val.l() {
            Ok(obj) => obj,
            Err(_) => {
                clear_pending_exception(env);
                return None;
            }
        },
        Err(_) => {
            clear_pending_exception(env);
            return None;
        }
    };
    if raw.is_null() {
        return None;
    }
    let array = JObjectArray::from(raw);
    let len = env.get_array_length(&array).ok()?;
    let mut out = Vec::with_capacity(len as usize);
    for i in 0..len {
        let elem = env.get_object_array_element(&array, i).ok()?;
        if elem.is_null() {
            return None;
        }
        let s: String = env.get_string(&JString::from(elem)).ok()?.into();
        out.push(s);
    }
    Some(out)
}

/// Compute and cache (per session) the SHA-256 hex digest of a `.class` resource loaded from
/// `decaf.rt.Driver.loader` without running any mod code.
fn loader_resource_sha256(env: &mut JNIEnv, session: u64, dotted_class: &str) -> Option<String> {
    let resource = format!("{}.class", dotted_class.replace('.', "/"));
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

/// Verify that every selected Mixin targeting `target_internal` matches one of `allowed`
/// `(dotted_mixin_class, sha256)` pairs, and that `selectedGameHooks` has no `"?"` / late
/// reselection and `auditRows` has no `"?"` unknown targets.
fn verify_audited_target_mixins(
    env: &mut JNIEnv,
    session: u64,
    target_internal: &str,
    allowed: &[(&str, &str)],
) -> bool {
    let Some(hooks) = read_entrypoint_strings(env, "selectedGameHooks") else {
        return false;
    };
    if hooks.iter().any(|h| h == "?") {
        return false;
    }
    let Some(rows) = read_entrypoint_strings(env, "auditRows") else {
        return false;
    };
    if rows.is_empty() {
        return false;
    }
    let target_dotted = target_internal.replace('/', ".");
    let mut matched = 0usize;
    for row in &rows {
        let mut parts = row.split('\t');
        let Some(_mod_id) = parts.next() else {
            return false;
        };
        let Some(mixin_raw) = parts.next() else {
            return false;
        };
        let Some(targets_raw) = parts.next() else {
            return false;
        };
        let Some(_members_raw) = parts.next() else {
            return false;
        };
        let mut targets_ours = false;
        for t in targets_raw.split(',') {
            if t == "?" {
                return false;
            }
            if t == target_internal || t == target_dotted {
                targets_ours = true;
            }
        }
        if !targets_ours {
            continue;
        }
        matched += 1;
        let mixin_dotted = mixin_raw.replace('/', ".");
        let Some(&(_, expected_sha)) = allowed.iter().find(|&&(cls, _)| cls == mixin_dotted) else {
            return false;
        };
        let Some(actual_sha) = loader_resource_sha256(env, session, &mixin_dotted) else {
            return false;
        };
        if actual_sha != expected_sha {
            return false;
        }
    }
    matched > 0
}

/// Check whether `EntityType$Builder` is only targeted by the audited Fabric API
/// `EntityTypeBuilderMixin` (`75466f...`), with complete selection and no late reselection.
pub(super) fn verified_entity_builder_mixins(env: &mut JNIEnv, session: u64) -> bool {
    verify_audited_target_mixins(
        env,
        session,
        "net/minecraft/world/entity/EntityType$Builder",
        &[(
            ENTITY_TYPE_BUILDER_MIXIN_CLASS,
            ENTITY_TYPE_BUILDER_MIXIN_SHA256,
        )],
    )
}

/// Check whether `BlockEntityType` is only targeted by audited mixins whose `<init>` effects are
/// accounted for (mutable `HashSet` snapshot + counted `BlockEntityType#<init>`).
fn verified_block_entity_init_mixins(env: &mut JNIEnv, session: u64) -> bool {
    verify_audited_target_mixins(env, session, OWNER, AUDITED_BLOCK_ENTITY_INIT_MIXINS)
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
        blocks_set: JObject<'l>,
        can_cmd: JObject<'l>,
        can_cmd_value: Option<bool>,
        uncertain_op: bool,
        count_super_init: bool,
        session: u64,
    },
    /// Direct `new BlockEntityType(factory, validBlocks)` or `new ExtendedBlockEntityType(...)`
    InitType {
        receiver: JObject<'l>,
        id: i64,
        factory: JObject<'l>,
        blocks: Vec<JObject<'l>>,
        extended: bool,
        can_cmd: Option<JObject<'l>>,
        can_cmd_value: Option<bool>,
        uncertain_op: bool,
        count_super_init: bool,
        session: u64,
    },
    /// `BlockEntityType.isValid(BlockState)`
    IsValid {
        valid_blocks: JObject<'l>,
        state: JObject<'l>,
    },
    /// `FabricBlockEntityType.addValidBlock(Block)`
    AddValidBlock {
        receiver: JObject<'l>,
        valid_blocks: JObject<'l>,
        block: JObject<'l>,
        session: u64,
    },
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
                blocks_set,
                can_cmd,
                can_cmd_value,
                uncertain_op,
                count_super_init,
                session,
            } => {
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
                        let init = MethodRef {
                            owner: OWNER.into(),
                            name: "<init>".into(),
                            descriptor: BE_INIT_DESC.into(),
                        };
                        state
                            .backend
                            .model_context()
                            .record_unknown_host_call(&init)
                            .map_err(native_fail)?;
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
                    let reference = match &pending_holder {
                        Some(reference) => Some(reference.clone()),
                        None => {
                            let window = state
                                .ledger
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .registry_window();
                            let reference = state
                                .backend
                                .host()
                                .begin_block_entity(&product_val, window);
                            pending_holder = reference.clone();
                            reference
                        }
                    };
                    if let Some(reference) = reference {
                        let holder = state.encode_value(env, reference, HOLDER)?;
                        state.pin_for_session(env, id, &product)?;
                        env.set_field(
                            &product,
                            "builtInRegistryHolder",
                            HOLDER,
                            JValue::Object(&holder),
                        )?;
                    }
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
                factory,
                blocks,
                extended,
                can_cmd,
                can_cmd_value,
                uncertain_op,
                count_super_init,
                session,
            } => {
                let set = env.new_object("java/util/HashSet", "()V", &[])?;
                for block in &blocks {
                    let _ = env.call_method(
                        &set,
                        "add",
                        "(Ljava/lang/Object;)Z",
                        &[JValue::Object(block)],
                    )?;
                }
                env.set_field(&receiver, "factory", SUPPLIER, JValue::Object(&factory))?;
                env.set_field(
                    &receiver,
                    "validBlocks",
                    "Ljava/util/Set;",
                    JValue::Object(&set),
                )?;
                if extended && let Some(can_cmd) = &can_cmd {
                    env.set_field(
                        &receiver,
                        "canPotentiallyExecuteCommands",
                        "Ljava/lang/Boolean;",
                        JValue::Object(can_cmd),
                    )?;
                }
                let mut super_init_counted = false;
                let mut pending_holder: Option<Value> = None;
                retrying(env, |state, env| {
                    if state.session_id != session
                        || !state.handles.java_origin(id)
                        || state.handles.record(id) != 0
                    {
                        return Err(Fail::Refuse("stale block entity type constructor".into()));
                    }
                    if count_super_init && !super_init_counted {
                        let init = MethodRef {
                            owner: OWNER.into(),
                            name: "<init>".into(),
                            descriptor: BE_INIT_DESC.into(),
                        };
                        state
                            .backend
                            .model_context()
                            .record_unknown_host_call(&init)
                            .map_err(native_fail)?;
                        super_init_counted = true;
                    }
                    let ty = if extended { EXTENDED } else { OWNER };
                    let product_val = state.decode_value(env, &receiver, &format!("L{ty};"))?;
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
                    if extended {
                        let reference = match &pending_holder {
                            Some(reference) => Some(reference.clone()),
                            None => {
                                let window = state
                                    .ledger
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner())
                                    .registry_window();
                                let reference = state
                                    .backend
                                    .host()
                                    .begin_block_entity(&product_val, window);
                                pending_holder = reference.clone();
                                reference
                            }
                        };
                        if let Some(reference) = reference {
                            let holder = state.encode_value(env, reference, HOLDER)?;
                            state.pin_for_session(env, id, &receiver)?;
                            env.set_field(
                                &receiver,
                                "builtInRegistryHolder",
                                HOLDER,
                                JValue::Object(&holder),
                            )?;
                        }
                    }
                    state.handles.mark_record(
                        id,
                        if extended {
                            if uncertain_op {
                                KIND_EXTENDED_BE_TYPE_UNCERTAIN_OP
                            } else {
                                KIND_EXTENDED_BE_TYPE
                            }
                        } else {
                            KIND_BE_TYPE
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
            Self::AddValidBlock {
                receiver,
                valid_blocks,
                block,
                session,
            } => {
                let _ = env.call_method(
                    &valid_blocks,
                    "add",
                    "(Ljava/lang/Object;)Z",
                    &[JValue::Object(&block)],
                )?;
                retrying(env, |state, env| {
                    if state.session_id != session {
                        return Err(Fail::Refuse("stale block entity addValidBlock".into()));
                    }
                    let recv_val = state.decode_value(env, &receiver, &format!("L{OWNER};"))?;
                    let block_val = state.decode_value(env, &block, BLOCK_DESC)?;
                    let _ = state
                        .backend
                        .host()
                        .block_entity_add_valid_block(&recv_val, block_val);
                    Ok(JObject::null())
                })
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

impl State {
    fn count_block_entity_call(&mut self, r: &MethodRef) -> Result<(), Fail> {
        self.backend.host_calls += 1;
        self.backend
            .model_context()
            .record_unknown_host_call(r)
            .map_err(native_fail)?;
        Err(Fail::Counted)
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
        if !is_owner(owner)
            || !self.facts.pinned_fabric_surface()
            || !self.routes.uses_facts(&self.facts)
        {
            return Ok(None);
        }
        if !is_shim_class(owner) || self.facts.class(owner).is_none() {
            return Ok(None);
        }
        let args = args.filter(|a| !a.is_null());
        let arity = args.map_or(Ok(0), |a| env.get_array_length(a))? as usize;
        let name = r.name.as_str();
        let desc = r.descriptor.as_str();

        // --- FabricBlockEntityTypeBuilder ---
        if owner == FABRIC_BUILDER {
            if self.mixin_targeted(env, &[FABRIC_BUILDER])? {
                self.count_block_entity_call(r)?;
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
                        "Cannot read the array length because \"elements\" is null",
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
                return Ok(None);
            };
            if route.kind != RouteKind::Virtual
                || !java_allocated(receiver)
                || !self.is_instance_of(env, recv, FABRIC_BUILDER)?
            {
                return Ok(None);
            }
            let Some(id) = self
                .handles
                .id(receiver)
                .filter(|id| self.handles.java_origin(*id))
            else {
                return Ok(None);
            };
            let kind = self.handles.record(id);
            if !matches!(kind, KIND_BUILDER | KIND_BUILDER_UNCERTAIN_OP) {
                return Ok(None);
            }
            match (name, desc, arity) {
                ("addBlock", d, 1) if d == format!("({BLOCK_DESC})L{FABRIC_BUILDER};") => {
                    let block = env.get_object_array_element(args.unwrap(), 0)?;
                    if !block.is_null() {
                        if !self.is_instance_of(env, &block, BLOCK)? {
                            return Ok(None);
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
                            "Cannot read the array length because \"elements\" is null",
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
                        self.count_block_entity_call(r)?;
                        unreachable!();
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
                _ => return Ok(None),
            }
        }

        // --- ExtendedBlockEntityType / BlockEntityType / FabricBlockEntityType ---
        if route.kind != RouteKind::Virtual || recv.is_null() {
            return Ok(None);
        }
        let Some(receiver) = receiver else {
            return Ok(None);
        };
        let extended_targeted = self.mixin_targeted(env, &[EXTENDED])?;
        let be_targeted = self.mixin_targeted(env, &[OWNER])?;
        let fabric_type_targeted = self.mixin_targeted(env, &[FABRIC_TYPE])?;

        // Direct constructors `BlockEntityType.<init>` / `ExtendedBlockEntityType.<init>`
        if route.is_constructor {
            if !java_allocated(receiver) {
                return Ok(None);
            }
            let Some(id) = self
                .handles
                .id(receiver)
                .filter(|id| self.handles.java_origin(*id))
            else {
                return Ok(None);
            };
            if self.handles.record(id) != 0 {
                return Ok(None);
            }
            if owner == OWNER && desc == BE_INIT_DESC && arity == 2 {
                let args = args.unwrap();
                let factory = env.get_object_array_element(args, 0)?;
                let set = env.get_object_array_element(args, 1)?;
                if be_targeted {
                    // Server-side `BlockEntityBuilders` loader-local `ExtendedBlockEntityType`
                    // calls `super(factory, blocks)` expecting the counted fallthrough +
                    // `block_entity_fields`. Leave that path untouched!
                    let loader_local_product = !set.is_null()
                        && self.registry_initialization == Some(true)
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
                    if !verified_block_entity_init_mixins(env, self.session_id) {
                        self.count_block_entity_call(r)?;
                    }
                }
                if !factory.is_null() {
                    if !self.is_instance_of(env, &factory, &SUPPLIER[1..SUPPLIER.len() - 1])? {
                        return Ok(None);
                    }
                    self.refuse_placeholder_object(env, &factory, SUPPLIER)?;
                }
                let blocks = if set.is_null() {
                    Vec::new()
                } else {
                    let Some(blocks) = self.read_safe_block_collection(env, &set)? else {
                        self.count_block_entity_call(r)?;
                        unreachable!();
                    };
                    blocks
                };
                self.backend.host_calls += 1;
                return Ok(Some(Produced::EntityData(entity_data::Call::BlockEntity(
                    Call::InitType {
                        receiver: env.new_local_ref(recv)?,
                        id,
                        factory,
                        blocks,
                        extended: false,
                        can_cmd: None,
                        can_cmd_value: None,
                        uncertain_op: false,
                        count_super_init: be_targeted,
                        session: self.session_id,
                    },
                ))));
            }
            if owner == EXTENDED && desc == EXTENDED_INIT_DESC && arity == 3 {
                if extended_targeted || be_targeted {
                    self.count_block_entity_call(r)?;
                }
                let args = args.unwrap();
                let factory = env.get_object_array_element(args, 0)?;
                let set = env.get_object_array_element(args, 1)?;
                let can_cmd = env.get_object_array_element(args, 2)?;
                if !factory.is_null() {
                    if !self.is_instance_of(env, &factory, &SUPPLIER[1..SUPPLIER.len() - 1])? {
                        return Ok(None);
                    }
                    self.refuse_placeholder_object(env, &factory, SUPPLIER)?;
                }
                let blocks = if set.is_null() {
                    Vec::new()
                } else {
                    let Some(blocks) = self.read_safe_block_collection(env, &set)? else {
                        self.count_block_entity_call(r)?;
                        unreachable!();
                    };
                    blocks
                };
                let can_cmd_value = if can_cmd.is_null() {
                    None
                } else {
                    Some(env.call_method(&can_cmd, "booleanValue", "()Z", &[])?.z()?)
                };
                let uncertain_op =
                    can_cmd_value.is_some() && self.backend.host().is_counted_numeric_answered();
                if self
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
                        factory,
                        blocks,
                        extended: true,
                        can_cmd: Some(can_cmd),
                        can_cmd_value,
                        uncertain_op,
                        count_super_init: false,
                        session: self.session_id,
                    },
                ))));
            }
            return Ok(None);
        }

        // Instance methods on tracked `BlockEntityType` / `ExtendedBlockEntityType`.
        // Also handle vanilla `BlockEntityTypes.*` `onlyOpCanSetNbt()` when untargeted.
        if matches!(owner, OWNER | EXTENDED)
            && name == "onlyOpCanSetNbt"
            && desc == "()Z"
            && arity == 0
        {
            if owner == EXTENDED && extended_targeted {
                self.count_block_entity_call(r)?;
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
                        self.count_block_entity_call(r)?;
                    }
                    let explicit = env
                        .get_field(recv, "canPotentiallyExecuteCommands", "Ljava/lang/Boolean;")?
                        .l()?;
                    if !explicit.is_null() {
                        if kind == KIND_EXTENDED_BE_TYPE_UNCERTAIN_OP {
                            self.count_block_entity_call(r)?;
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
                    // `canPotentiallyExecuteCommands == null` delegates to `super.onlyOpCanSetNbt()`.
                    if be_targeted {
                        self.count_block_entity_call(r)?;
                    }
                    self.backend.host_calls += 1;
                    return Ok(Some(Produced::Value(
                        Value::Int(0),
                        Arc::clone(&route.result),
                    )));
                }
                if kind == KIND_BE_TYPE {
                    if be_targeted {
                        self.count_block_entity_call(r)?;
                    }
                    self.backend.host_calls += 1;
                    return Ok(Some(Produced::Value(
                        Value::Int(0),
                        Arc::clone(&route.result),
                    )));
                }
            }
            if be_targeted {
                self.count_block_entity_call(r)?;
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
            return Ok(None);
        }

        if !java_allocated(receiver) {
            return Ok(None);
        }
        let Some(id) = self
            .handles
            .id(receiver)
            .filter(|id| self.handles.java_origin(*id))
        else {
            return Ok(None);
        };
        let kind = self.handles.record(id);
        if !matches!(
            kind,
            KIND_BE_TYPE | KIND_EXTENDED_BE_TYPE | KIND_EXTENDED_BE_TYPE_UNCERTAIN_OP
        ) {
            return Ok(None);
        }

        // `BlockEntityType.isValid(BlockState)`
        if matches!(owner, OWNER | EXTENDED)
            && name == "isValid"
            && desc == format!("({BLOCK_STATE_DESC})Z")
            && arity == 1
        {
            if be_targeted || (kind != KIND_BE_TYPE && extended_targeted) {
                self.count_block_entity_call(r)?;
            }
            let state = env.get_object_array_element(args.unwrap(), 0)?;
            if state.is_null() {
                self.backend.host_calls += 1;
                return Err(npe(
                    "Cannot invoke \"net.minecraft.world.level.block.state.BlockState.getBlock()\" because \"state\" is null",
                ));
            }
            if !self.is_instance_of(env, &state, BLOCK_STATE)? {
                return Ok(None);
            }
            self.refuse_placeholder_object(env, &state, BLOCK_STATE_DESC)?;
            let valid_blocks = env.get_field(recv, "validBlocks", "Ljava/util/Set;")?.l()?;
            if valid_blocks.is_null() {
                return Ok(None);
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
        if matches!(owner, OWNER | EXTENDED)
            && name == "builtInRegistryHolder"
            && desc == format!("(){HOLDER}")
            && arity == 0
        {
            if (be_targeted && !verified_block_entity_init_mixins(env, self.session_id))
                || (kind != KIND_BE_TYPE && extended_targeted)
            {
                self.count_block_entity_call(r)?;
            }
            let holder = env.get_field(recv, "builtInRegistryHolder", HOLDER)?.l()?;
            if holder.is_null() {
                return Ok(None);
            }
            self.backend.host_calls += 1;
            return Ok(Some(Produced::GlobalObject(holder)));
        }

        // `FabricBlockEntityType.addValidBlock(Block)`
        if matches!(owner, FABRIC_TYPE | OWNER | EXTENDED)
            && name == "addValidBlock"
            && desc == format!("({BLOCK_DESC})V")
            && arity == 1
        {
            if fabric_type_targeted || be_targeted || (kind != KIND_BE_TYPE && extended_targeted) {
                self.count_block_entity_call(r)?;
            }
            let block = env.get_object_array_element(args.unwrap(), 0)?;
            if block.is_null() {
                self.backend.host_calls += 1;
                return Err(npe("block"));
            }
            if !self.is_instance_of(env, &block, BLOCK)? {
                return Ok(None);
            }
            self.refuse_placeholder_object(env, &block, BLOCK_DESC)?;
            let valid_blocks = env.get_field(recv, "validBlocks", "Ljava/util/Set;")?.l()?;
            if valid_blocks.is_null() {
                return Ok(None);
            }
            self.backend.host_calls += 1;
            return Ok(Some(Produced::EntityData(entity_data::Call::BlockEntity(
                Call::AddValidBlock {
                    receiver: env.new_local_ref(recv)?,
                    valid_blocks,
                    block,
                    session: self.session_id,
                },
            ))));
        }

        Ok(None)
    }

    fn build_fabric_block_entity<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        r: &MethodRef,
        recv: &JObject,
        builder_kind: u8,
    ) -> Result<Option<Produced<'l>>, Fail> {
        if self.mixin_targeted(env, &[EXTENDED])? {
            self.count_block_entity_call(r)?;
        }
        let be_targeted = self.mixin_targeted(env, &[OWNER])?;
        if be_targeted && !verified_block_entity_init_mixins(env, self.session_id) {
            self.count_block_entity_call(r)?;
        }
        let factory = env.get_field(recv, "factory", FACTORY_DESC)?.l()?;
        if factory.is_null() {
            self.backend.host_calls += 1;
            return Err(npe("null"));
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
        if self
            .facts
            .class("net/minecraft/core/Holder$Reference")
            .is_some()
        {
            self.require_initialized("net/minecraft/core/Holder$Reference")?;
        }
        self.backend.host_calls += 1;
        Ok(Some(Produced::EntityData(entity_data::Call::BlockEntity(
            Call::Build {
                blocks_set,
                can_cmd,
                can_cmd_value,
                uncertain_op: builder_kind == KIND_BUILDER_UNCERTAIN_OP,
                count_super_init: be_targeted,
                session: self.session_id,
            },
        ))))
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
        let window = self
            .ledger
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .registry_window();
        let Some(reference) = self.backend.host().begin_block_entity(product, window) else {
            return Ok(());
        };
        // 26.3 BlockEntityType.<init> bci 4..27. MappedRegistry owns the
        // pending pair by identity even before a registry key exists.
        self.pin_for_session(env, id, receiver)?;
        let holder = self.encode_value(env, reference, HOLDER)?;
        env.set_field(
            receiver,
            "builtInRegistryHolder",
            HOLDER,
            JValue::Object(&holder),
        )?;
        env.set_field(receiver, "factory", SUPPLIER, JValue::Object(factory))?;
        env.set_field(
            receiver,
            "validBlocks",
            "Ljava/util/Set;",
            JValue::Object(blocks),
        )?;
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
        for &(cls, sha) in AUDITED_BLOCK_ENTITY_INIT_MIXINS {
            assert!(cls.contains('.'), "expected dotted mixin class: {cls}");
            assert_eq!(sha.len(), 64, "bad sha256 length for {cls}");
            assert!(
                sha.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')),
                "non-hex sha256 for {cls}"
            );
        }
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
public final class BeProbe {
    public static FabricBlockEntityTypeBuilder.Factory<BlockEntity> factory() {
        return (pos, state) -> null;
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
            let _session = install(State::try_new(StdHost::with_counted_history(), facts)?);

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

            // 1. `create(factory, null)` throws NullPointerException with 0 unknown host calls.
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
            assert!(err.contains("NullPointerException"), "{err}");

            // 2. `create(null, blocks).build()` throws NullPointerException.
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
            let err = crate::java_error(env);
            assert!(err.contains("NullPointerException"), "{err}");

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

            // 4. `isValid(null)` and `addValidBlock(null)` throw NullPointerException; `addValidBlock(dirt)` mutates only `first`.
            assert!(
                env.call_method(&first, "isValid", &is_valid_sig, &[JValue::Object(&JObject::null())])
                    .is_err()
            );
            assert!(crate::java_error(env).contains("NullPointerException"));
            let add_valid_sig = format!("({BLOCK_DESC})V");
            assert!(
                env.call_method(&first, "addValidBlock", &add_valid_sig, &[JValue::Object(&JObject::null())])
                    .is_err()
            );
            assert!(crate::java_error(env).contains("NullPointerException"));
            env.call_method(&first, "addValidBlock", &add_valid_sig, &[JValue::Object(&dirt)])
                .map_err(|_| crate::java_error(env))?;
            assert!(
                env.call_method(&first, "isValid", &is_valid_sig, &[JValue::Object(&dirt_state)])
                    .unwrap()
                    .z()
                    .unwrap()
            );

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
                assert_eq!(s.backend.host().unknown_host_call_count(), 0);
                assert!(s.backend.host().registrations().iter().any(|reg| {
                    reg.registry == "minecraft:block_entity_type" && reg.id == "demo:furnace"
                }));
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

            // 7. Mixin honesty guard: unverified Mixin targeting `BlockEntityType` causes `isValid`,
            //    `addValidBlock`, and `build()` to count (`Fail::Counted`).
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

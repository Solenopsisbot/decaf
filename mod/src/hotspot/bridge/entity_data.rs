//! `SynchedEntityData.defineId` on HotSpot (wave 1220 P4) plus exact MC 26.3
//! `EntityType$Builder` / `EntityType` / `EntityDimensions` / `EntityAttachment` and
//! `BlockEntityType` / `FabricBlockEntityTypeBuilder` bridge dispatch (Wave 2 Lane W2-G).
//!
//! 26.3 `defineId(Class, EntityDataSerializer)` (`javap -c -p`, logging aside: the debug-only
//! caller check never runs at the server's INFO level) is
//! `id = ID_REGISTRY.define(clazz); if (id > 254) throw new IllegalArgumentException("Data value
//! id is too big with " + id + "! (Max is 254)"); return serializer.createAccessor(id);`.
//! `ClassTreeIdRegistry.define` answers the nearest class in `clazz`'s superclass chain that has
//! defined an id, plus one (0 if none has), and stores it for `clazz` before that check
//! (`StdHost::take_entity_data_id`). `EntityDataSerializer.createAccessor` is an interface
//! default, `new EntityDataAccessor<>(id, this)`, which every vanilla serializer inherits; and
//! the accessor is a record whose canonical constructor stores both fields.
//!
//! `EntityDataSerializer.forValueType(codec)` (Friends&Foes) is one capturing `invokedynamic`: a
//! fresh `EntityDataSerializer$ForValueType` lambda whose `codec()` runs the interface's private
//! `lambda$forValueType$0(codec)`, `aload_0; areturn`. `ForValueType.copy(value)` is
//! `aload_1; areturn`. The JVM links that very lambda in the pinned shim interface
//! (`DfuCodecs.valueTypeSerializer`), and the two bodies hand back their operand. A counted
//! placeholder operand is not answered here: the call counts, as before. The factory registers
//! nothing: `FabricEntityDataRegistry.register` stays counted, so no serializer reaches the game.
//!
//! For `EntityType$Builder` / `EntityType` / `EntityDimensions` / `EntityAttachment`:
//! * Any selected unverified Mixin targeting `EntityType$Builder` causes all builder calls to
//!   count (`Fail::Counted`) rather than falling through to the host's uncounted builder model.
//!   Only the SHA-256-pinned Fabric API `EntityTypeBuilderMixin` (`75466f...`), which is a no-op
//!   for vanilla `EntityType$Builder` chains, is accepted when M1 confirms the same live membership.
//! * Any selected Mixin targeting `EntityType` causes all `EntityType` getters to count.
//! * Any selected Mixin targeting `EntityDimensions` / `EntityAttachment` / `EntityAttachments`
//!   causes calls on that class to count.
//! * Varargs (`passengerAttachments(float...)`, `passengerAttachments(Vec3...)`,
//!   `requiredFeatures(FeatureFlag...)`), `Vec3` coordinates, null-argument `NullPointerException`s,
//!   placeholder checks, and `getDefaultLootTable()` are marshalled cleanly across JNI.
use super::entity_refusals::{Blocker, BuildState, Companion};
use super::*;
use crate::runtime::MethodRef;
use crate::runtime::entity_builder::{
    CategoryCapacityEdit, FactoryEdits, HelperEdit, MOB_CATEGORY,
};

const SYNCHED: &str = "net/minecraft/network/syncher/SynchedEntityData";
const ACCESSOR: &str = "net/minecraft/network/syncher/EntityDataAccessor";
const SERIALIZER: &str = "net/minecraft/network/syncher/EntityDataSerializer";
const SERIALIZER_DESC: &str = "Lnet/minecraft/network/syncher/EntityDataSerializer;";
const DEFINE_ID: &str = "(Ljava/lang/Class;Lnet/minecraft/network/syncher/EntityDataSerializer;)Lnet/minecraft/network/syncher/EntityDataAccessor;";
const ACCESSOR_CTOR: &str = "(ILnet/minecraft/network/syncher/EntityDataSerializer;)V";
const ID_REGISTRY: &str = "net/minecraft/util/ClassTreeIdRegistry";
const VALUE_SERIALIZER: &str = "net/minecraft/network/syncher/EntityDataSerializer$ForValueType";
const STREAM_CODEC: &str = "net/minecraft/network/codec/StreamCodec";
const FOR_VALUE_TYPE: &str = "(Lnet/minecraft/network/codec/StreamCodec;)Lnet/minecraft/network/syncher/EntityDataSerializer;";
/// The body javac made for the lambda of `forValueType`: it returns the captured codec.
const VALUE_CODEC: &str = "lambda$forValueType$0";
const VALUE_CODEC_DESC: &str =
    "(Lnet/minecraft/network/codec/StreamCodec;)Lnet/minecraft/network/codec/StreamCodec;";

const ENTITY_BUILDER: &str = "net/minecraft/world/entity/EntityType$Builder";
pub(super) const ENTITY_TYPE: &str = "net/minecraft/world/entity/EntityType";
const ENTITY_TYPES: &str = "net/minecraft/world/entity/EntityTypes";
const BLOCK_TAGS: &str = "net/minecraft/tags/BlockTags";
const ENTITY_DIMENSIONS: &str = "net/minecraft/world/entity/EntityDimensions";
const ENTITY_ATTACHMENT: &str = "net/minecraft/world/entity/EntityAttachment";
const ENTITY_ATTACHMENTS: &str = "net/minecraft/world/entity/EntityAttachments";
const ENTITY_ATTACHMENTS_BUILDER: &str = "net/minecraft/world/entity/EntityAttachments$Builder";
/// `Handles::record` kinds for `EntityDimensions` (disjoint from `item_values` `1..=9` and `block_entities` `20..=24`).
const KIND_DIMENSIONS: u8 = 25;
const KIND_DIMENSIONS_UNCERTAIN: u8 = 26;
const VEC3: &str = "net/minecraft/world/phys/Vec3";
const VEC3_DESC: &str = "Lnet/minecraft/world/phys/Vec3;";
const FEATURE_FLAG: &str = "net/minecraft/world/flag/FeatureFlag";
const FEATURE_FLAG_DESC: &str = "Lnet/minecraft/world/flag/FeatureFlag;";
const RESOURCE_KEY_CLASS: &str = "net/minecraft/resources/ResourceKey";
const RESOURCE_KEY_DESC: &str = "Lnet/minecraft/resources/ResourceKey;";
const TAG_KEY_DESC: &str = "Lnet/minecraft/tags/TagKey;";
const MOB_CATEGORY_DESC: &str = "Lnet/minecraft/world/entity/MobCategory;";
const ENTITY_FACTORY_DESC: &str = "Lnet/minecraft/world/entity/EntityType$EntityFactory;";

/// These models require the boxed bridge's live selection and JVM object checks.
/// A lane has only handle ids, so it cannot safely answer them through StdHost.
pub(super) fn needs_boxed_route(r: &MethodRef) -> bool {
    matches!(
        r.owner.as_str(),
        ENTITY_BUILDER
            | ENTITY_DIMENSIONS
            | ENTITY_ATTACHMENT
            | ENTITY_ATTACHMENTS
            | ENTITY_ATTACHMENTS_BUILDER
    ) || block_entities::is_owner(&r.owner)
        || (r.owner == BLOCK_TAGS && r.name == "DEFAULT_IMMUNE_TO")
        || (r.owner == ENTITY_TYPE
            && (crate::runtime::entity_builder::is_modeled_entity_type_getter(
                &r.name,
                &r.descriptor,
            ) || r
                .descriptor
                .ends_with(['Z', 'B', 'C', 'S', 'I', 'J', 'F', 'D'])))
}

fn is_entity_build(r: &MethodRef) -> bool {
    r.owner == ENTITY_BUILDER && r.name == "build"
}

/// The check that fails when `edit` only holds before the registry freeze and the launch is not in
/// an entrypoint that runs before it. See `State::entity_types_open`.
fn helper_phase_refusal(edit: &HelperEdit, before_freeze: bool) -> Option<&'static str> {
    (edit.before_freeze() && !before_freeze).then_some("registry_phase")
}

/// `EntityType$Builder.createNothing`, the smaller of the calls a [`CategoryCapacityEdit`] is for.
fn category_factory() -> MethodRef {
    MethodRef {
        owner: ENTITY_BUILDER.into(),
        name: "createNothing".into(),
        descriptor: format!("({MOB_CATEGORY_DESC})L{ENTITY_BUILDER};"),
    }
}

/// The host's reasons not to `build` `receiver`, for the report.
fn build_call_blockers(host: &crate::runtime::StdHost, receiver: &Value) -> Vec<&'static str> {
    if placeholder_call(receiver).is_some() {
        return vec!["receiver_placeholder"];
    }
    host.entity_build_blockers(receiver)
}

/// Whether the first argument is a counted placeholder, asked as `refuse_placeholder_object`
/// asks but without decoding it. `None` when the query failed.
fn placeholder_key(env: &mut JNIEnv, args: Option<&JObjectArray>) -> Option<bool> {
    let mut check = || -> jni::errors::Result<bool> {
        let Some(args) = args.filter(|args| !args.is_null()) else {
            return Ok(false);
        };
        if env.get_array_length(args)? == 0 {
            return Ok(false);
        }
        let key = env.get_object_array_element(args, 0)?;
        env.call_static_method(
            "decaf/rt/Placeholders",
            "isPlaceholder",
            "(Ljava/lang/Object;)Z",
            &[JValue::Object(&key)],
        )?
        .z()
    };
    let answer = check().ok();
    if answer.is_none() {
        block_entities::clear_pending_exception(env);
    }
    answer
}

/// `GameMixins.targetedType`: a selected game-target mixin names the runtime class of `object`,
/// a superclass or an interface of either, so a method the JVM dispatches on `object` (the
/// serializer's `createAccessor`) may not be its 26.3 body.
fn targeted_type(env: &mut JNIEnv, object: &JObject) -> Result<bool, Fail> {
    Ok(env
        .call_static_method(
            "decaf/rt/GameMixins",
            "targetedType",
            "(Ljava/lang/Object;)Z",
            &[JValue::Object(object)],
        )?
        .z()?)
}

pub(crate) enum Call<'l> {
    /// `serializer.createAccessor(id)`, dispatched by the JVM on the mod's own serializer object.
    CreateAccessor { serializer: JObject<'l>, id: i32 },
    /// The interface default's body: `new EntityDataAccessor<>(id, this)`.
    NewAccessor { serializer: JObject<'l>, id: i32 },
    /// `EntityDataSerializer.forValueType(codec)`: the lambda over this codec, or over null.
    NewValueSerializer(JObject<'l>),
    /// Builders and products keep their factory, and products keep their resolved
    /// loot Optional. The JVM traces these edges, including factory cycles.
    BuilderResult {
        owner: Value,
        descriptor: Arc<str>,
        factory: JObject<'l>,
        loot: Option<Option<Value>>,
        /// The live loot key a `HelperEdit::keeps_keys` proof was given, or null. It is held
        /// here so it cannot be collected before the product holds it.
        live_loot: JObject<'l>,
        session: u64,
    },
    /// Lazily materialize a field on the actual product. The JVM traces it for
    /// precisely the lifetime of its owner, independently of builder reuse.
    Stored {
        product: JObject<'l>,
        field: &'static str,
        descriptor: &'static str,
        make: Box<Call<'l>>,
    },
    /// Real JVM `EntityDimensions` record allocated via `EntityDimensions(Marker)` (because
    /// `EntityDimensions` is a `final` shim class outside `EXACT_SHIM_ALLOWLIST`).
    NewDimensions {
        width: f32,
        height: f32,
        eye_height: f32,
        fixed: bool,
        uncertain: bool,
        session: u64,
    },
    /// `BlockEntityType` / `FabricBlockEntityTypeBuilder` released operations (`block_entities.rs`).
    BlockEntity(block_entities::Call<'l>),
}

impl<'l> Call<'l> {
    pub(super) fn run(self, env: &mut JNIEnv<'l>) -> Result<JObject<'l>, Fail> {
        match self {
            Self::CreateAccessor { serializer, id } => Ok(env
                .call_method(
                    &serializer,
                    "createAccessor",
                    format!("(I)L{ACCESSOR};"),
                    &[JValue::Int(id)],
                )?
                .l()?),
            Self::NewAccessor { serializer, id } => {
                // The record's own constructor route stores the fields; a counted one would
                // hand back an accessor with id 0 and no serializer.
                let before = item_values::counted_total(env)?;
                let made = env.new_object(
                    ACCESSOR,
                    ACCESSOR_CTOR,
                    &[JValue::Int(id), JValue::Object(&serializer)],
                )?;
                if item_values::counted_total(env)? != before {
                    return Err(Fail::Refuse("entity data accessor was counted".into()));
                }
                Ok(made)
            }
            Self::NewValueSerializer(codec) => Ok(env
                .call_static_method(
                    "decaf/rt/DfuCodecs",
                    "valueTypeSerializer",
                    "(Ljava/lang/Object;)Ljava/lang/Object;",
                    &[JValue::Object(&codec)],
                )?
                .l()?),
            Self::BuilderResult {
                owner,
                descriptor,
                factory,
                loot,
                live_loot,
                session,
            } => {
                // Retry carrier encoding after class initialization, never of/build.
                // encode_value reuses a live key (and its original fields) or installs
                // the prefixed Identifier as the first location of a new generation.
                let (object, key) = retrying(env, |state, env| {
                    if state.session_id != session {
                        return Err(Fail::Refuse("stale entity builder result".into()));
                    }
                    let object = state.encode_value(env, owner.clone(), &descriptor)?;
                    state.hold_pending_entity_type(env, &owner, &object)?;
                    let key = match &loot {
                        Some(Some(key)) => {
                            state.encode_value(env, key.clone(), RESOURCE_KEY_DESC)?
                        }
                        _ => JObject::null(),
                    };
                    Ok((object, key))
                })?;
                if !live_loot.is_null() && !env.is_same_object(&live_loot, &key)? {
                    return Err(Fail::Refuse("loot table key changed during build".into()));
                }
                if !factory.is_null() {
                    env.set_field(
                        &object,
                        "factory",
                        ENTITY_FACTORY_DESC,
                        JValue::Object(&factory),
                    )?;
                }
                if loot.is_some() {
                    let optional = env
                        .call_static_method(
                            "java/util/Optional",
                            "ofNullable",
                            "(Ljava/lang/Object;)Ljava/util/Optional;",
                            &[JValue::Object(&key)],
                        )?
                        .l()?;
                    env.set_field(
                        &object,
                        "lootTable",
                        "Ljava/util/Optional;",
                        JValue::Object(&optional),
                    )?;
                }
                Ok(object)
            }
            Self::Stored {
                product,
                field,
                descriptor,
                make,
            } => {
                let made = make.run(env)?;
                // Construction may have reentered the bridge through class initialization.
                let previous = env.get_field(&product, field, descriptor)?.l()?;
                if !previous.is_null() {
                    return Ok(previous);
                }
                env.set_field(&product, field, descriptor, JValue::Object(&made))?;
                Ok(made)
            }
            Self::NewDimensions {
                width,
                height,
                eye_height,
                fixed,
                uncertain,
                session,
            } => {
                let marker = JObject::null();
                let dims = env.new_object(
                    ENTITY_DIMENSIONS,
                    "(Ldecaf/rt/Marker;)V",
                    &[JValue::Object(&marker)],
                )?;
                env.set_field(&dims, "width", "F", JValue::Float(width))?;
                env.set_field(&dims, "height", "F", JValue::Float(height))?;
                env.set_field(&dims, "eyeHeight", "F", JValue::Float(eye_height))?;
                env.set_field(&dims, "fixed", "Z", JValue::Bool(u8::from(fixed)))?;
                retrying(env, |state, env| {
                    if state.session_id != session {
                        return Err(Fail::Refuse("stale entity dimensions".into()));
                    }
                    let val = state.decode_value(env, &dims, &format!("L{ENTITY_DIMENSIONS};"))?;
                    let Some(id) = state
                        .handles
                        .id(&val)
                        .filter(|id| state.handles.java_origin(*id))
                    else {
                        return Err(Fail::Refuse("entity dimensions missing handle".into()));
                    };
                    state.handles.mark_record(
                        id,
                        if uncertain {
                            KIND_DIMENSIONS_UNCERTAIN
                        } else {
                            KIND_DIMENSIONS
                        },
                    );
                    state.backend.host().register_jvm_entity_dimensions(
                        &val, width, height, eye_height, fixed, uncertain,
                    );
                    Ok(env.new_local_ref(&dims)?)
                })
            }
            Self::BlockEntity(call) => call.run(env),
        }
    }
}

fn npe(message: &str) -> Fail {
    Fail::Throw {
        class: "java/lang/NullPointerException".into(),
        message: Some(message.into()),
    }
}

fn throw_no_message(env: &mut JNIEnv, class: &str) -> Fail {
    if let Ok(ex) = env.new_object(class, "()V", &[]) {
        let _ = env.throw(jni::objects::JThrowable::from(ex));
        return Fail::Jni;
    }
    Fail::Throw {
        class: class.into(),
        message: None,
    }
}

fn npe_none(env: &mut JNIEnv) -> Fail {
    throw_no_message(env, "java/lang/NullPointerException")
}

fn entity_native_fail(env: &mut JNIEnv, err: NativeError) -> Fail {
    match native_fail(err) {
        Fail::Throw {
            class,
            message: Some(message),
        } if class == "java/lang/NullPointerException" && message.starts_with("Cannot invoke ") => {
            match env
                .call_static_method("decaf/rt/Carriers", "hasImplicitNullDetails", "()Z", &[])
                .and_then(|v| v.z())
            {
                Ok(false) => npe_none(env),
                Ok(true) => Fail::Throw {
                    class,
                    message: Some(message),
                },
                Err(_) => Fail::Jni,
            }
        }
        Fail::Throw {
            class,
            message: None,
        } => throw_no_message(env, &class),
        other => other,
    }
}

impl State {
    fn entity_data_surface(&mut self, env: &mut JNIEnv) -> Result<bool, Fail> {
        if let Some(known) = self.item_values.entity_surface {
            return Ok(known);
        }
        let known = env
            .call_static_method("decaf/rt/Carriers", "isEntityDataSurface", "()Z", &[])?
            .z()?;
        self.item_values.entity_surface = Some(known);
        Ok(known)
    }

    /// The pinned shims of `forValueType` (`Carriers.isValueSerializerSurface`), checked once per
    /// session.
    fn value_serializer_surface(&mut self, env: &mut JNIEnv) -> Result<bool, Fail> {
        if let Some(known) = self.item_values.value_serializer_surface {
            return Ok(known);
        }
        let known = env
            .call_static_method("decaf/rt/Carriers", "isValueSerializerSurface", "()Z", &[])?
            .z()?;
        self.item_values.value_serializer_surface = Some(known);
        Ok(known)
    }

    /// `EntityDataSerializer.forValueType(codec)`, the body of the lambda it makes, and
    /// `ForValueType.copy(value)` (module docs). `None` leaves the call to the host, which
    /// counts it.
    fn value_serializer_answer<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        route: &Route,
        recv: &JObject,
        args: Option<&JObjectArray>,
    ) -> Result<Option<Produced<'l>>, Fail> {
        let r = &route.member;
        let (makes, copies) = match (r.owner.as_str(), r.name.as_str(), r.descriptor.as_str()) {
            (SERIALIZER, "forValueType", FOR_VALUE_TYPE) => (true, false),
            (SERIALIZER, VALUE_CODEC, VALUE_CODEC_DESC) => (false, false),
            (VALUE_SERIALIZER, "copy", "(Ljava/lang/Object;)Ljava/lang/Object;") => (false, true),
            _ => return Ok(None),
        };
        let kind = if copies {
            RouteKind::Virtual
        } else {
            RouteKind::Static
        };
        if route.kind != kind
            || recv.is_null() == copies
            || self.backend.host_only
            || !self.facts.pinned_fabric_surface()
            || !self.routes.uses_facts(&self.facts)
            || !self.value_serializer_surface(env)?
        {
            return Ok(None);
        }
        // Mixin's own selection, and the launch's record of every target it lists.
        for class in [SERIALIZER, VALUE_SERIALIZER] {
            if !self.backend.host().game_class_exact(class) || self.mixin_targeted(env, &[class])? {
                return Ok(None);
            }
        }
        let Some(args) = args.filter(|a| !a.is_null()) else {
            return Ok(None);
        };
        if env.get_array_length(args)? != 1 || placeholder_key(env, Some(args)) != Some(false) {
            return Ok(None);
        }
        let operand = env.get_object_array_element(args, 0)?;
        if copies {
            if !self.is_instance_of(env, recv, VALUE_SERIALIZER)? || targeted_type(env, recv)? {
                return Ok(None);
            }
            self.refuse_placeholder_object(env, recv, SERIALIZER_DESC)?;
        } else if !operand.is_null() && !self.is_instance_of(env, &operand, STREAM_CODEC)? {
            return Ok(None);
        }
        self.backend.host_calls += 1;
        Ok(Some(if makes {
            Produced::EntityData(Call::NewValueSerializer(operand))
        } else {
            Produced::GlobalObject(operand)
        }))
    }

    pub(super) fn count_entity_call<T>(&mut self, r: &MethodRef) -> Result<T, Fail> {
        self.backend.host_calls += 1;
        self.backend
            .model_context()
            .record_unknown_host_call(r)
            .map_err(native_fail)?;
        Err(Fail::Counted)
    }

    /// [`Self::count_entity_call`], naming the check that refused the call for the opt-in
    /// `fabric_entity_factory_refusals`.
    fn refuse_entity_call<T>(
        &mut self,
        r: &MethodRef,
        check: &'static str,
        owner: Option<&str>,
    ) -> Result<T, Fail> {
        if let Some(refusals) = &mut self.entity_refusals {
            refusals.note(check, owner);
        }
        self.count_entity_call(r)
    }

    /// Record a factory already refused, with what the checks see on each companion now. These
    /// are the gate's own queries. No companion has an allowed injected interface, so none of
    /// them reads class bytes.
    fn record_entity_refusal(&mut self, env: &mut JNIEnv, r: &MethodRef) {
        let mut companions = Vec::new();
        if !env.exception_check().unwrap_or(true) {
            for &owner in crate::runtime::entity_builder::entity_companions(r) {
                let known = block_entities::owner_known(env, owner);
                let targeted = self.mixin_targeted(env, &[owner]).ok();
                if targeted.is_none() {
                    block_entities::clear_pending_exception(env);
                }
                let mixins = self.backend.host().entity_mixins(owner);
                let mixins = mixins.map(|edits| {
                    let names = edits.iter().map(|edit| edit.summary.mixin.clone());
                    names.collect()
                });
                companions.push(Companion {
                    owner: owner.into(),
                    known,
                    targeted,
                    mixins,
                });
            }
        }
        if let Some(refusals) = &mut self.entity_refusals {
            let member = format!("{}#{}{}", r.owner, r.name, r.descriptor);
            refusals.refuse(member, companions);
        }
    }

    /// Name the check about to refuse a `build`. Other calls keep the note they have.
    fn note_build_refusal(&mut self, r: &MethodRef, check: &'static str, owner: Option<&str>) {
        if let Some(refusals) = &mut self.entity_refusals
            && is_entity_build(r)
        {
            refusals.note(check, owner);
        }
    }

    /// The host refused a `build` that passed the bridge's checks: name its reason, or
    /// `fallback` when it has none of those it can state. A Mixin on a class in `proven` did not
    /// refuse it.
    fn note_host_build_refusal(
        &mut self,
        r: &MethodRef,
        receiver: Option<&Value>,
        proven: &[&str],
        fallback: &'static str,
    ) {
        if self.entity_refusals.is_none() || !is_entity_build(r) {
            return;
        }
        let host = self.backend.host();
        let hooked = crate::runtime::entity_builder::entity_companions(r)
            .iter()
            .copied()
            .find(|owner| !proven.contains(owner) && host.entity_owner_hooked(owner));
        let (check, owner) = match hooked {
            Some(owner) => ("host_companion_hooked", Some(owner)),
            None => receiver
                .and_then(|receiver| build_call_blockers(host, receiver).first().copied())
                .map_or((fallback, None), |check| (check, Some(ENTITY_BUILDER))),
        };
        self.note_build_refusal(r, check, owner);
    }

    /// Record a `build` already refused, with every other check known to fail. Only the gate's
    /// queries that read no class bytes and fill no cache run here.
    fn record_entity_build_refusal(
        &mut self,
        env: &mut JNIEnv,
        r: &MethodRef,
        receiver: Option<&Value>,
        args: Option<&JObjectArray>,
    ) {
        let mut state = BuildState::default();
        let full = self
            .entity_refusals
            .as_ref()
            .is_none_or(|refusals| refusals.builds.full());
        if !full {
            if let Some(receiver) = receiver {
                state.call = build_call_blockers(self.backend.host(), receiver);
            }
            if !env.exception_check().unwrap_or(true) {
                match placeholder_key(env, args) {
                    Some(true) => state.call.push("key_placeholder"),
                    Some(false) => {}
                    None => state.call.push("key_query_failed"),
                }
                self.find_build_blockers(env, r, &mut state);
            }
        }
        if let Some(refusals) = &mut self.entity_refusals {
            let member = format!("{}#{}{}", r.owner, r.name, r.descriptor);
            refusals.refuse_build(member, state);
        }
    }

    /// Ask each launch and class check of `build` on its own, in gate order, where the gate
    /// stops at the first that fails.
    fn find_build_blockers(&mut self, env: &mut JNIEnv, r: &MethodRef, state: &mut BuildState) {
        let noted = self.entity_refusals.as_ref().and_then(|r| r.noted());
        let stopped_at_selection =
            noted.is_some_and(|(check, owner)| owner.is_none() && check.starts_with("selection_"));
        let owner_refused = noted == Some(("owner_unknown", Some(ENTITY_BUILDER)));
        let audit_refused = noted == Some(("builder_mixins_unverified", Some(ENTITY_BUILDER)));
        let launch = |check| Blocker {
            owner: None,
            checks: vec![check],
            mixins: None,
        };
        let mut blockers = Vec::new();
        if let Some(check) = block_entities::selection_refusal(env) {
            blockers.push(launch(check));
        }

        // The builder's own `entityOwnerKnown` can hash an injected interface, so only the
        // gate's answer is used.
        if stopped_at_selection {
            state.unchecked.push("builder_owner");
        }
        let mut checks = Vec::new();
        if owner_refused {
            checks.push("owner_unknown");
        }
        if self.backend.host().entity_mixins(ENTITY_BUILDER).is_none() {
            checks.push("host_selection_unknown");
        }
        if !checks.is_empty() {
            blockers.push(Blocker {
                owner: Some(ENTITY_BUILDER),
                checks,
                mixins: self.backend.host().entity_reported_mixins(ENTITY_BUILDER),
            });
        }

        for &owner in crate::runtime::entity_builder::entity_companions(r) {
            if owner == ENTITY_TYPE && self.backend.session().enter().entity_type_edit(r).is_some()
            {
                if !self.entity_types_open() {
                    blockers.push(Blocker {
                        owner: Some(owner),
                        checks: vec!["registry_phase"],
                        mixins: self.backend.host().entity_reported_mixins(owner),
                    });
                }
                state.unchecked.push("product_proof");
                continue;
            }
            // A proof here still needs its live check, which hashes class files.
            let helper = self.backend.session().enter().factory_helper_edit(r, owner);
            if let Some(edit) = helper {
                let checks: Vec<_> = helper_phase_refusal(&edit, self.entity_types_open())
                    .into_iter()
                    .collect();
                if !checks.is_empty() {
                    blockers.push(Blocker {
                        owner: Some(owner),
                        checks,
                        mixins: self.backend.host().entity_reported_mixins(owner),
                    });
                }
                if !state.unchecked.contains(&"helper_proof") {
                    state.unchecked.push("helper_proof");
                }
                continue;
            }
            let mut checks = Vec::new();
            if !block_entities::owner_known(env, owner) {
                checks.push("owner_unknown");
            }
            match self.mixin_targeted(env, &[owner]) {
                Ok(true) => checks.push("mixin_targeted"),
                Ok(false) => {}
                Err(_) => {
                    block_entities::clear_pending_exception(env);
                    checks.push("mixin_query_failed");
                }
            }
            if self.backend.host().entity_owner_hooked(owner) {
                checks.push("host_selection_hooked");
            }
            if !checks.is_empty() {
                blockers.push(Blocker {
                    owner: Some(owner),
                    checks,
                    mixins: self.backend.host().entity_reported_mixins(owner),
                });
            }
        }
        if !self.facts.pinned_fabric_surface() || !self.routes.uses_facts(&self.facts) {
            blockers.push(launch("surface_unpinned"));
        }

        // The audit of the builder's Mixins comes after all of these and hashes class files.
        if audit_refused {
            blockers.push(Blocker {
                owner: Some(ENTITY_BUILDER),
                checks: vec!["builder_mixins_unverified"],
                mixins: self.backend.host().entity_reported_mixins(ENTITY_BUILDER),
            });
        } else if !blockers.is_empty() {
            let targeted = self.mixin_targeted(env, &[ENTITY_BUILDER]);
            if targeted.is_err() {
                block_entities::clear_pending_exception(env);
            }
            if targeted.unwrap_or(true) || self.backend.host().entity_owner_hooked(ENTITY_BUILDER) {
                state.unchecked.push("builder_mixins");
            }
        }
        if !self.entity_types_open() {
            blockers.push(launch("registry_phase"));
        }
        state.blockers = Some(blockers);
    }

    /// Forget the size or loot table of the entity builder behind `object`, whose `field` a mod
    /// wrote through an access widener. The host itself created every builder it has a row for,
    /// so an object without a host value has nothing to forget. Mints no value.
    pub(crate) fn forget_written_builder_field(
        &mut self,
        env: &mut JNIEnv,
        object: &JObject,
        field: &MethodRef,
        present: Option<bool>,
    ) -> Result<(), Fail> {
        if object.is_null() {
            // Boundary could not exclude any tracked builder as the receiver.
            self.backend.host().forget_unidentified_builder_field(field);
            return Ok(());
        }
        let id = match self.upcall(env, Upcall::Describe, &[JValue::Object(object).as_jni()]) {
            Ok(Answer::Long(id)) => id,
            failure => {
                // The caller can catch the JNI failure. No live builder can then be
                // excluded as the write's receiver, but built products are independent.
                self.backend.host().forget_unidentified_builder_field(field);
                return Err(failure.err().unwrap_or(Fail::Jni));
            }
        };
        if let Some(builder) = self.handles.get(id).cloned() {
            self.backend
                .host()
                .forget_written_builder_field(&builder, field, present);
        }
        Ok(())
    }

    /// Extract `(x, y, z)` ONLY from a verified host `GameValue` `Vec3` (`client/vec3/...` or
    /// `vec3/...`). Shimmed `java_allocated` `new Vec3(x, y, z)` objects leave their JVM `x`/`y`/`z`
    /// fields unpopulated (`0.0`), so we NEVER read JVM fields from them (P1-7).
    fn extract_vec3_coords(
        &mut self,
        env: &mut JNIEnv,
        obj: &JObject,
    ) -> Result<Option<[f64; 3]>, Fail> {
        if !self.is_instance_of(env, obj, VEC3)? {
            return Ok(None);
        }
        self.refuse_placeholder_object(env, obj, VEC3_DESC)?;
        let val = self.decode_value(env, obj, VEC3_DESC)?;
        if let Value::Host(h) = &val
            && h.kind() == HostKind::GameValue
            && let Some(coords) = h
                .key()
                .strip_prefix("client/vec3/")
                .or_else(|| h.key().strip_prefix("vec3/"))
        {
            let mut parts = coords.split(',');
            if let (Some(x), Some(y), Some(z), None) = (
                parts.next().and_then(|s| s.parse::<f64>().ok()),
                parts.next().and_then(|s| s.parse::<f64>().ok()),
                parts.next().and_then(|s| s.parse::<f64>().ok()),
                parts.next(),
            ) {
                return Ok(Some([x, y, z]));
            }
        }
        Ok(None)
    }

    fn extract_attachment_kind(
        &mut self,
        env: &mut JNIEnv,
        obj: &JObject,
    ) -> Result<Option<&'static str>, Fail> {
        if !self.is_instance_of(env, obj, ENTITY_ATTACHMENT)? {
            return Ok(None);
        }
        let att_desc = format!("L{ENTITY_ATTACHMENT};");
        self.refuse_placeholder_object(env, obj, &att_desc)?;
        let val = self.decode_value(env, obj, &att_desc)?;
        let name = env
            .call_method(obj, "name", "()Ljava/lang/String;", &[])
            .and_then(|v| v.l())
            .ok()
            .and_then(|s| {
                if s.is_null() {
                    None
                } else {
                    env.get_string(&JString::from(s)).ok().map(String::from)
                }
            })
            .or_else(|| {
                if let Value::Ref(Some(text)) = &val {
                    text.strip_prefix("enum/net/minecraft/world/entity/EntityAttachment/")
                        .map(str::to_owned)
                } else {
                    None
                }
            });
        Ok(match name.as_deref() {
            Some("PASSENGER") => Some("PASSENGER"),
            Some("VEHICLE") => Some("VEHICLE"),
            Some("NAME_TAG") => Some("NAME_TAG"),
            Some("WARDEN_CHEST") => Some("WARDEN_CHEST"),
            _ => None,
        })
    }

    /// Dispatch a verified `EntityType$Builder` call directly into `StdHost` (bypassing the
    /// default whole-owner gate on `ENTITY_BUILDER` ONLY after `verified_entity_builder_mixins`
    /// proved that only the audited no-op Fabric `EntityTypeBuilderMixin` targets it).
    fn dispatch_verified_entity_builder<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        route: &Route,
        receiver: Option<&Value>,
        recv: &JObject,
        args: Option<&JObjectArray>,
        mut edits: FactoryEdits,
    ) -> Result<Option<Produced<'l>>, Fail> {
        let r = &route.member;
        let decoded_args = match args {
            Some(arr) => match self.args(env, arr, &route.params, None) {
                Ok(decoded) => decoded,
                Err(refused) => {
                    self.note_build_refusal(r, "arguments_refused", None);
                    return Err(refused);
                }
            },
            None => Vec::new(),
        };
        let proven: Vec<_> = edits
            .helpers
            .iter()
            .map(HelperEdit::owner)
            .chain(edits.entity_type.as_ref().map(|_| ENTITY_TYPE))
            .collect();
        // ModernFix may keep every key. Only the JVM knows whether this one's object is live.
        let mut live_loot = JObject::null();
        let mut lost_loot = false;
        if let Some(proof) = edits.key_lifetime() {
            if key_call_missed() {
                self.backend.host().note_unnamed_resource_key();
            }
            if let (Some(receiver), [key]) = (receiver, decoded_args.as_slice())
                && let Some(loot) = self.backend.host().entity_build_loot_key(receiver, key)
            {
                if let Some(id) = self.handles.id(&loot) {
                    live_loot = self.object_for(env, id)?;
                }
                let live = !live_loot.is_null();
                proof.set_loot_key_live(live);
                lost_loot = !self.backend.host().loot_key_settled(&loot, live);
            }
        }
        let counted_before = self.backend.host().unknown_host_call_count();
        let answer = {
            let Backend {
                session,
                next_object,
                ..
            } = &mut self.backend;
            let host = session.as_mut().expect("open model session").host_mut();
            *next_object = (*next_object).max(host.allocation_floor().0);
            let res = host.dispatch_audited_entity_builder(
                r,
                receiver,
                &decoded_args,
                next_object,
                edits,
            );
            host.raise_allocation_floor(*next_object, 0);
            res
        };
        match answer {
            Some(Ok(val)) => {
                if self.backend.host().unknown_host_call_count() != counted_before
                    || placeholder_call(&val).is_some()
                {
                    self.note_host_build_refusal(r, receiver, &proven, "result_counted");
                    self.backend.host_calls += 1;
                    self.backend
                        .session()
                        .enter()
                        .note_counted_call(r, crate::runtime::OperandTier::Other);
                    return Err(Fail::Counted);
                }
                self.backend.host_calls += 1;
                if let Some(recv_val) = receiver
                    && val == *recv_val
                    && !recv.is_null()
                {
                    return Ok(Some(Produced::GlobalObject(env.new_local_ref(recv)?)));
                }
                // The constructor reads BlockTags.DEFAULT_IMMUNE_TO. Root any live
                // pre-launch tags from that initialization before the builder escapes,
                // even when no TagKey is subsequently encoded on this thread.
                if matches!(r.name.as_str(), "of" | "createNothing") {
                    self.promote_static_keys(env)?;
                }
                let factory = match (r.name.as_str(), args) {
                    ("of", Some(args)) => env.get_object_array_element(args, 0)?,
                    ("build", _) => env.get_field(recv, "factory", ENTITY_FACTORY_DESC)?.l()?,
                    _ => JObject::null(),
                };
                let loot = if r.name == "build" {
                    self.backend.host().entity_type_default_loot_table(&val)
                } else {
                    None
                };
                // The product's key gets its object below, unless that fails.
                if let Some(Some(key)) = &loot {
                    self.backend.host().note_answered_resource_key(key);
                }
                if is_entity_build(r) {
                    self.note_pending_entity_type(&val);
                }
                if is_entity_build(r) || !factory.is_null() || loot.is_some() {
                    return Ok(Some(Produced::EntityData(Call::BuilderResult {
                        owner: val,
                        descriptor: Arc::clone(&route.result),
                        factory,
                        loot,
                        live_loot,
                        session: self.session_id,
                    })));
                }
                Ok(Some(Produced::Value(val, Arc::clone(&route.result))))
            }
            Some(Err(NativeError::UnknownHostCall(_))) => {
                if lost_loot {
                    self.note_build_refusal(r, "loot_key_history", Some(RESOURCE_KEY_CLASS));
                } else {
                    self.note_host_build_refusal(r, receiver, &proven, "host_refused");
                }
                self.backend.host_calls += 1;
                self.backend
                    .session()
                    .enter()
                    .note_counted_call(r, crate::runtime::OperandTier::Other);
                Err(Fail::Counted)
            }
            Some(Err(err)) => {
                self.note_build_refusal(r, "host_error", None);
                self.backend.host_calls += 1;
                Err(entity_native_fail(env, err))
            }
            None => {
                self.note_host_build_refusal(r, receiver, &proven, "host_unanswered");
                self.count_entity_call(r)
            }
        }
    }

    fn entity_builder_answer<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        route: &Route,
        receiver: Option<&Value>,
        recv: &JObject,
        args: Option<&JObjectArray>,
        edits: FactoryEdits,
    ) -> Result<Option<Produced<'l>>, Fail> {
        let r = &route.member;
        // Dynamic carriers override toString and route it as Object.toString.
        // 26.3 EntityType.toString returns the stored descriptionId unchanged.
        let owner = if r.owner == "java/lang/Object"
            && r.name == "toString"
            && r.descriptor == "()Ljava/lang/String;"
            && matches!(receiver, Some(Value::Host(h)) if self.backend.host().is_built_entity_type_exact(h))
        {
            if !block_entities::selection_complete(env)
                || !block_entities::owner_known(env, ENTITY_TYPE)
            {
                return self.count_entity_call(r);
            }
            ENTITY_TYPE
        } else {
            r.owner.as_str()
        };
        let name = r.name.as_str();
        let desc = r.descriptor.as_str();
        let pinned = self.facts.pinned_fabric_surface() && self.routes.uses_facts(&self.facts);

        // Companion `BlockTags.DEFAULT_IMMUNE_TO`: gate against unpinned surface and Mixins (P1-2).
        if owner == BLOCK_TAGS
            && route.kind == RouteKind::StaticField
            && name == "DEFAULT_IMMUNE_TO"
        {
            if !pinned
                || self.mixin_targeted(env, &[BLOCK_TAGS])?
                || self.backend.host().entity_owner_hooked(BLOCK_TAGS)
            {
                return self.count_entity_call(r);
            }
            return Ok(None);
        }

        if !matches!(
            owner,
            ENTITY_BUILDER
                | ENTITY_TYPE
                | ENTITY_DIMENSIONS
                | ENTITY_ATTACHMENT
                | ENTITY_ATTACHMENTS
                | ENTITY_ATTACHMENTS_BUILDER
        ) {
            return Ok(None);
        }

        // Unpinned surface: NEVER fall through to un-gated `StdHost` for modeled builder/getter
        // routes (P1-2). Leave `EntityType` static fields (like `EntityType.CODEC`) alone.
        if !pinned {
            if owner == ENTITY_TYPE {
                if route.kind != RouteKind::StaticField
                    && crate::runtime::entity_builder::is_modeled_entity_type_getter(
                        name, desc,
                    )
                {
                    return self.count_entity_call(r);
                }
                return Ok(None);
            }
            return self.refuse_entity_call(r, "surface_unpinned", None);
        }

        let args = args.filter(|a| !a.is_null());
        let arity = args.map_or(Ok(0), |a| env.get_array_length(a))? as usize;

        // --- EntityDimensions / EntityAttachment / EntityAttachments ---
        if matches!(
            owner,
            ENTITY_DIMENSIONS | ENTITY_ATTACHMENT | ENTITY_ATTACHMENTS | ENTITY_ATTACHMENTS_BUILDER
        ) {
            if self.mixin_targeted(env, &[owner])? || self.backend.host().entity_owner_hooked(owner)
            {
                return self.count_entity_call(r);
            }
            if owner == ENTITY_DIMENSIONS {
                return self.entity_dimensions_answer(env, route, receiver, recv, args, arity);
            }
            return Ok(None);
        }

        // --- EntityType ---
        if owner == ENTITY_TYPE {
            if route.kind == RouteKind::StaticField {
                return Ok(None);
            }
            let modeled_getter =
                crate::runtime::entity_builder::is_modeled_entity_type_getter(name, desc);
            let targeted = self.mixin_targeted(env, &[ENTITY_TYPE])?
                || self.backend.host().entity_owner_hooked(ENTITY_TYPE)
                || (name == "onlyOpCanSetNbt"
                    && (self.mixin_targeted(env, &[ENTITY_TYPES])?
                        || !block_entities::owner_known(env, ENTITY_TYPES)
                        || self.backend.host().entity_owner_hooked(ENTITY_TYPES)));
            if targeted && modeled_getter {
                return self.count_entity_call(r);
            }
            // P1-4 + P2-2: Guard tainted/unregistered/standalone `EntityType` getters BEFORE
            // `Backend::dispatch` so neither whole-builder taint nor standalone entities can
            // leak neutral `0`/`false` primitives!
            if route.kind == RouteKind::Virtual
                && let Some(receiver) = receiver
            {
                if modeled_getter
                    && self
                        .backend
                        .host()
                        .entity_type_getter_must_count(receiver, name, desc)
                {
                    return self.count_entity_call(r);
                }
                if self
                    .backend
                    .host()
                    .is_standalone_built_entity_type(receiver)
                    && (!modeled_getter || !self.backend.host().is_registered_entity_type(receiver))
                {
                    return self.count_entity_call(r);
                }
            }
            if modeled_getter
                && route.kind == RouteKind::Virtual
                && arity == 0
                && let Some(receiver) = receiver
                && self.backend.host().is_registered_entity_type(receiver)
            {
                let (field, descriptor) = match name {
                    "getDimensions" => (
                        "dimensions",
                        "Lnet/minecraft/world/entity/EntityDimensions;",
                    ),
                    "getDefaultLootTable" => ("lootTable", "Ljava/util/Optional;"),
                    "getDescriptionId" | "toString" => ("descriptionId", "Ljava/lang/String;"),
                    "requiredFeatures" => (
                        "requiredFeatures",
                        "Lnet/minecraft/world/flag/FeatureFlagSet;",
                    ),
                    _ => return Ok(None),
                };
                let stored = env.get_field(recv, field, descriptor)?.l()?;
                if !stored.is_null() {
                    self.backend.host_calls += 1;
                    return Ok(Some(Produced::GlobalObject(stored)));
                }
                let make = match name {
                    "getDimensions" => {
                        let Some((width, height, eye_height)) =
                            self.backend.host().entity_type_exact_dims(receiver)
                        else {
                            return self.count_entity_call(r);
                        };
                        Call::NewDimensions {
                            width,
                            height,
                            eye_height,
                            fixed: false,
                            uncertain: false,
                            session: self.session_id,
                        }
                    }
                    // The constructor stores even Optional.empty(). A missing
                    // field cannot be reconstructed from the current interner.
                    "getDefaultLootTable" => return self.count_entity_call(r),
                    _ => {
                        let value = if name == "requiredFeatures" {
                            let Some(set) = self.backend.host().entity_type_feature_set(receiver)
                            else {
                                return self.count_entity_call(r);
                            };
                            self.encode_value(env, set, descriptor)?
                        } else {
                            let Some(id) = self.backend.host().entity_type_description_id(receiver)
                            else {
                                return self.count_entity_call(r);
                            };
                            env.new_string(id)?.into()
                        };
                        env.set_field(recv, field, descriptor, JValue::Object(&value))?;
                        self.backend.host_calls += 1;
                        return Ok(Some(Produced::GlobalObject(value)));
                    }
                };
                self.backend.host_calls += 1;
                return Ok(Some(Produced::EntityData(Call::Stored {
                    product: env.new_local_ref(recv)?,
                    field,
                    descriptor,
                    make: Box::new(make),
                })));
            }
            return Ok(None);
        }

        // --- EntityType$Builder ---
        let builder_targeted = self.mixin_targeted(env, &[ENTITY_BUILDER])?
            || self.backend.host().entity_owner_hooked(ENTITY_BUILDER);
        if builder_targeted
            && !block_entities::verified_entity_builder_mixins(
                env,
                self.session_id,
                self.backend.host(),
            )
        {
            return self.refuse_entity_call(r, "builder_mixins_unverified", Some(ENTITY_BUILDER));
        }

        if route.kind == RouteKind::Static && recv.is_null() {
            let category = match (name, arity) {
                ("of", 2) => {
                    let args = args.unwrap();
                    let factory = env.get_object_array_element(args, 0)?;
                    let category = env.get_object_array_element(args, 1)?;
                    if !factory.is_null() {
                        self.refuse_placeholder_object(env, &factory, ENTITY_FACTORY_DESC)?;
                    }
                    category
                }
                ("createNothing", 1) => env.get_object_array_element(args.unwrap(), 0)?,
                _ => return self.count_entity_call(r),
            };
            // Null categories have no registration row with a verified origin.
            if category.is_null() {
                return self.count_entity_call(r);
            }
            self.refuse_placeholder_object(env, &category, MOB_CATEGORY_DESC)?;
            return self.dispatch_verified_entity_builder(env, route, None, recv, args, edits);
        }

        if route.kind != RouteKind::Virtual || recv.is_null() {
            self.note_build_refusal(r, "call_shape", None);
            return self.count_entity_call(r);
        }
        let Some(receiver) = receiver else {
            self.note_build_refusal(r, "call_shape", None);
            return self.count_entity_call(r);
        };
        let ret_builder = format!("L{ENTITY_BUILDER};");

        match (name, desc, arity) {
            ("passengerAttachments", d, 1) if d == format!("([F){ret_builder}") => {
                let arr_obj = env.get_object_array_element(args.unwrap(), 0)?;
                if arr_obj.is_null() {
                    self.backend.host_calls += 1;
                    return Err(npe(
                        "Cannot read the array length because \"<local2>\" is null",
                    ));
                }
                let arr = JFloatArray::from(arr_obj);
                let len = env.get_array_length(&arr)? as usize;
                let mut raw = vec![0.0_f32; len];
                if len > 0 {
                    env.get_float_array_region(&arr, 0, &mut raw)?;
                }
                let values: Vec<Value> = raw
                    .into_iter()
                    .map(|f| Value::Float(f64::from(f)))
                    .collect();
                match self
                    .backend
                    .host()
                    .entity_builder_passenger_floats(receiver, &values)
                {
                    Some(Ok(_)) => {
                        self.backend.host_calls += 1;
                        Ok(Some(Produced::GlobalObject(env.new_local_ref(recv)?)))
                    }
                    Some(Err(err)) => Err(entity_native_fail(env, err)),
                    None => self.count_entity_call(r),
                }
            }
            ("passengerAttachments", d, 1) if d == format!("([{VEC3_DESC}){ret_builder}") => {
                let arr_obj = env.get_object_array_element(args.unwrap(), 0)?;
                if arr_obj.is_null() {
                    self.backend.host_calls += 1;
                    return Err(npe(
                        "Cannot read the array length because \"<local2>\" is null",
                    ));
                }
                let arr = JObjectArray::from(arr_obj);
                let len = env.get_array_length(&arr)?;
                let mut points = Vec::with_capacity(len as usize);
                for i in 0..len {
                    let elem = env.get_object_array_element(&arr, i)?;
                    if elem.is_null() {
                        points.push(None);
                    } else {
                        let Some(coords) = self.extract_vec3_coords(env, &elem)? else {
                            return self.count_entity_call(r);
                        };
                        points.push(Some(coords));
                    }
                }
                match self
                    .backend
                    .host()
                    .entity_builder_passenger_vec3s(receiver, &points)
                {
                    Some(Ok(_)) => {
                        self.backend.host_calls += 1;
                        Ok(Some(Produced::GlobalObject(env.new_local_ref(recv)?)))
                    }
                    Some(Err(err)) => Err(entity_native_fail(env, err)),
                    None => self.count_entity_call(r),
                }
            }
            ("vehicleAttachment", d, 1) if d == format!("({VEC3_DESC}){ret_builder}") => {
                let vec = env.get_object_array_element(args.unwrap(), 0)?;
                let point = if vec.is_null() {
                    None
                } else {
                    let Some(coords) = self.extract_vec3_coords(env, &vec)? else {
                        return self.count_entity_call(r);
                    };
                    Some(coords)
                };
                match self
                    .backend
                    .host()
                    .entity_builder_attach_vec3(receiver, "VEHICLE", point)
                {
                    Some(Ok(_)) => {
                        self.backend.host_calls += 1;
                        Ok(Some(Produced::GlobalObject(env.new_local_ref(recv)?)))
                    }
                    Some(Err(err)) => Err(entity_native_fail(env, err)),
                    None => self.count_entity_call(r),
                }
            }
            ("attach", d, 2) if d == format!("(L{ENTITY_ATTACHMENT};{VEC3_DESC}){ret_builder}") => {
                let args = args.unwrap();
                let att = env.get_object_array_element(args, 0)?;
                if att.is_null() {
                    self.backend.host_calls += 1;
                    return Err(npe(
                        "Cannot invoke \"Object.getClass()\" because \"key\" is null",
                    ));
                }
                let Some(kind) = self.extract_attachment_kind(env, &att)? else {
                    return self.count_entity_call(r);
                };
                let vec = env.get_object_array_element(args, 1)?;
                let point = if vec.is_null() {
                    None
                } else {
                    let Some(coords) = self.extract_vec3_coords(env, &vec)? else {
                        return self.count_entity_call(r);
                    };
                    Some(coords)
                };
                match self
                    .backend
                    .host()
                    .entity_builder_attach_vec3(receiver, kind, point)
                {
                    Some(Ok(_)) => {
                        self.backend.host_calls += 1;
                        Ok(Some(Produced::GlobalObject(env.new_local_ref(recv)?)))
                    }
                    Some(Err(err)) => Err(entity_native_fail(env, err)),
                    None => self.count_entity_call(r),
                }
            }
            ("attach", d, 4) if d == format!("(L{ENTITY_ATTACHMENT};FFF){ret_builder}") => {
                let args = args.unwrap();
                let att = env.get_object_array_element(args, 0)?;
                if att.is_null() {
                    self.backend.host_calls += 1;
                    return Err(npe(
                        "Cannot invoke \"Object.getClass()\" because \"key\" is null",
                    ));
                }
                let Some(kind) = self.extract_attachment_kind(env, &att)? else {
                    return self.count_entity_call(r);
                };
                let x = self.record_operand(env, args, 1, "F")?.f()?;
                let y = self.record_operand(env, args, 2, "F")?.f()?;
                let z = self.record_operand(env, args, 3, "F")?.f()?;
                match self.backend.host().entity_builder_attach_vec3(
                    receiver,
                    kind,
                    Some([f64::from(x), f64::from(y), f64::from(z)]),
                ) {
                    Some(Ok(_)) => {
                        self.backend.host_calls += 1;
                        Ok(Some(Produced::GlobalObject(env.new_local_ref(recv)?)))
                    }
                    Some(Err(err)) => Err(entity_native_fail(env, err)),
                    None => self.count_entity_call(r),
                }
            }
            ("requiredFeatures", d, 1) if d == format!("([{FEATURE_FLAG_DESC}){ret_builder}") => {
                let arr_obj = env.get_object_array_element(args.unwrap(), 0)?;
                if arr_obj.is_null() {
                    self.backend.host_calls += 1;
                    return Err(npe_none(env));
                }
                let arr = JObjectArray::from(arr_obj);
                let len = env.get_array_length(&arr)?;
                let mut flags = Vec::with_capacity(len as usize);
                for i in 0..len {
                    let elem = env.get_object_array_element(&arr, i)?;
                    if elem.is_null() {
                        flags.push(Value::Ref(None));
                    } else {
                        if !self.is_instance_of(env, &elem, FEATURE_FLAG)? {
                            return Err(Fail::Refuse("invalid feature flag element".into()));
                        }
                        self.refuse_placeholder_object(env, &elem, FEATURE_FLAG_DESC)?;
                        flags.push(self.decode_value(env, &elem, FEATURE_FLAG_DESC)?);
                    }
                }
                let counted_before = self.backend.host().unknown_host_call_count();
                match self
                    .backend
                    .host()
                    .entity_builder_required_features(receiver, &flags)
                {
                    Some(Ok(val)) => {
                        if self.backend.host().unknown_host_call_count() != counted_before
                            || placeholder_call(&val).is_some()
                        {
                            self.backend.host_calls += 1;
                            self.backend
                                .session()
                                .enter()
                                .note_counted_call(r, crate::runtime::OperandTier::Other);
                            return Err(Fail::Counted);
                        }
                        self.backend.host_calls += 1;
                        Ok(Some(Produced::GlobalObject(env.new_local_ref(recv)?)))
                    }
                    Some(Err(NativeError::UnknownHostCall(_))) => {
                        self.backend.host_calls += 1;
                        self.backend
                            .session()
                            .enter()
                            .note_counted_call(r, crate::runtime::OperandTier::Other);
                        Err(Fail::Counted)
                    }
                    Some(Err(err)) => {
                        self.backend.host_calls += 1;
                        Err(native_fail(err))
                    }
                    None => self.count_entity_call(r),
                }
            }
            ("immuneTo", d, 1) if d == format!("({TAG_KEY_DESC}){ret_builder}") => {
                let arr = args.unwrap();
                let tag = env.get_object_array_element(arr, 0)?;
                if !tag.is_null() {
                    self.refuse_placeholder_object(env, &tag, TAG_KEY_DESC)?;
                }
                self.dispatch_verified_entity_builder(
                    env,
                    route,
                    Some(receiver),
                    recv,
                    Some(arr),
                    edits,
                )
            }
            ("build", d, 1) if d == format!("({RESOURCE_KEY_DESC})L{ENTITY_TYPE};") => {
                let arr = args.unwrap();
                let key = env.get_object_array_element(arr, 0)?;
                if let Some(Err(err)) = self
                    .backend
                    .host()
                    .check_entity_builder_build(receiver, key.is_null())
                {
                    // The lookup that no proof covers, or an unknown null point, comes first.
                    if self.backend.host().entity_build_outside_proof(
                        receiver,
                        key.is_null(),
                        &edits,
                    ) {
                        self.note_build_refusal(r, "helper_operands", Some(ENTITY_BUILDER));
                        return self.count_entity_call(r);
                    }
                    self.backend.host_calls += 1;
                    return Err(entity_native_fail(env, err));
                }
                if key.is_null() {
                    // Untracked builder with null key: count honestly.
                    self.note_host_build_refusal(r, Some(receiver), &[], "host_refused");
                    return self.count_entity_call(r);
                }
                if let Err(refused) = self.refuse_placeholder_object(env, &key, RESOURCE_KEY_DESC) {
                    self.note_build_refusal(r, "key_placeholder", Some(RESOURCE_KEY_CLASS));
                    return Err(refused);
                }
                // The constructor asks the registry for its holder after everything above.
                if !self.entity_types_open() {
                    return self.refuse_entity_call(r, "registry_phase", None);
                }
                self.dispatch_verified_entity_builder(
                    env,
                    route,
                    Some(receiver),
                    recv,
                    Some(arr),
                    edits,
                )
            }
            _ => {
                self.dispatch_verified_entity_builder(env, route, Some(receiver), recv, args, edits)
            }
        }
    }

    fn entity_dimensions_answer<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        route: &Route,
        receiver: Option<&Value>,
        recv: &JObject,
        args: Option<&JObjectArray>,
        arity: usize,
    ) -> Result<Option<Produced<'l>>, Fail> {
        let r = &route.member;
        let name = r.name.as_str();
        let desc = r.descriptor.as_str();
        let ret = format!("L{ENTITY_DIMENSIONS};");
        if route.kind == RouteKind::Static && recv.is_null() {
            if matches!(name, "scalable" | "fixed") && desc == format!("(FF){ret}") && arity == 2 {
                let args = args.unwrap();
                let width = self.record_operand(env, args, 0, "F")?.f()?;
                let height = self.record_operand(env, args, 1, "F")?.f()?;
                let uncertain = self.backend.host().is_counted_numeric_answered();
                self.backend.host_calls += 1;
                return Ok(Some(Produced::EntityData(Call::NewDimensions {
                    width,
                    height,
                    eye_height: height * 0.85_f32,
                    fixed: name == "fixed",
                    uncertain,
                    session: self.session_id,
                })));
            }
            return self.count_entity_call(r);
        }
        let Some(receiver) = receiver else {
            return self.count_entity_call(r);
        };
        if route.kind != RouteKind::Virtual
            || !java_allocated(receiver)
            || !self.is_instance_of(env, recv, ENTITY_DIMENSIONS)?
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
        if !matches!(kind, KIND_DIMENSIONS | KIND_DIMENSIONS_UNCERTAIN) {
            return self.count_entity_call(r);
        }
        let uncertain = kind == KIND_DIMENSIONS_UNCERTAIN;
        match (name, desc, arity) {
            ("width", "()F", 0) => {
                if uncertain {
                    return self.count_entity_call(r);
                }
                self.backend.host_calls += 1;
                Ok(Some(item_values::read_field(
                    env, recv, "width", "F", route,
                )?))
            }
            ("height", "()F", 0) => {
                if uncertain {
                    return self.count_entity_call(r);
                }
                self.backend.host_calls += 1;
                Ok(Some(item_values::read_field(
                    env, recv, "height", "F", route,
                )?))
            }
            ("eyeHeight", "()F", 0) => {
                if uncertain {
                    return self.count_entity_call(r);
                }
                self.backend.host_calls += 1;
                Ok(Some(item_values::read_field(
                    env,
                    recv,
                    "eyeHeight",
                    "F",
                    route,
                )?))
            }
            ("fixed", "()Z", 0) => {
                self.backend.host_calls += 1;
                Ok(Some(item_values::read_field(
                    env, recv, "fixed", "Z", route,
                )?))
            }
            ("scale", d, 1) if d == format!("(F){ret}") => {
                let factor = self.record_operand(env, args.unwrap(), 0, "F")?.f()?;
                let fixed = env.get_field(recv, "fixed", "Z")?.z()?;
                let tainted = uncertain || self.backend.host().is_counted_numeric_answered();
                if fixed {
                    self.backend.host_calls += 1;
                    return Ok(Some(Produced::GlobalObject(env.new_local_ref(recv)?)));
                }
                // P1-6: Under taint when `!fixed`, `factor` may be `1.0f` (which returns `this`),
                // so allocating a fresh object breaks `dims.scale(x) == dims`: count honestly!
                if tainted {
                    return self.count_entity_call(r);
                }
                if factor == 1.0_f32 {
                    self.backend.host_calls += 1;
                    return Ok(Some(Produced::GlobalObject(env.new_local_ref(recv)?)));
                }
                let width = env.get_field(recv, "width", "F")?.f()?;
                let height = env.get_field(recv, "height", "F")?.f()?;
                let eh = env.get_field(recv, "eyeHeight", "F")?.f()?;
                self.backend.host_calls += 1;
                Ok(Some(Produced::EntityData(Call::NewDimensions {
                    width: width * factor,
                    height: height * factor,
                    eye_height: eh * factor,
                    fixed: false,
                    uncertain: false,
                    session: self.session_id,
                })))
            }
            ("scale", d, 2) if d == format!("(FF){ret}") => {
                let args = args.unwrap();
                let wf = self.record_operand(env, args, 0, "F")?.f()?;
                let hf = self.record_operand(env, args, 1, "F")?.f()?;
                let fixed = env.get_field(recv, "fixed", "Z")?.z()?;
                let tainted = uncertain || self.backend.host().is_counted_numeric_answered();
                if fixed {
                    self.backend.host_calls += 1;
                    return Ok(Some(Produced::GlobalObject(env.new_local_ref(recv)?)));
                }
                if tainted {
                    return self.count_entity_call(r);
                }
                if wf == 1.0_f32 && hf == 1.0_f32 {
                    self.backend.host_calls += 1;
                    return Ok(Some(Produced::GlobalObject(env.new_local_ref(recv)?)));
                }
                let width = env.get_field(recv, "width", "F")?.f()?;
                let height = env.get_field(recv, "height", "F")?.f()?;
                let eh = env.get_field(recv, "eyeHeight", "F")?.f()?;
                self.backend.host_calls += 1;
                Ok(Some(Produced::EntityData(Call::NewDimensions {
                    width: width * wf,
                    height: height * hf,
                    eye_height: eh * hf,
                    fixed: false,
                    uncertain: false,
                    session: self.session_id,
                })))
            }
            ("withEyeHeight", d, 1) if d == format!("(F){ret}") => {
                let eh = self.record_operand(env, args.unwrap(), 0, "F")?.f()?;
                let width = env.get_field(recv, "width", "F")?.f()?;
                let height = env.get_field(recv, "height", "F")?.f()?;
                let fixed = env.get_field(recv, "fixed", "Z")?.z()?;
                let tainted = uncertain || self.backend.host().is_counted_numeric_answered();
                self.backend.host_calls += 1;
                Ok(Some(Produced::EntityData(Call::NewDimensions {
                    width,
                    height,
                    eye_height: eh,
                    fixed,
                    uncertain: tainted,
                    session: self.session_id,
                })))
            }
            _ => self.count_entity_call(r),
        }
    }

    /// `class` and its superclasses below `Object`, as internal names; `None` if a game-target
    /// mixin may change one's synced data pool, or if the walk reaches a null superclass before
    /// `java.lang.Object` (an interface or primitive class, or `Object` itself): 26.3's
    /// `ClassTreeIdRegistry.getLastIdFor` never tests for null and throws `NullPointerException`
    /// there, storing nothing (review P1-2, JDK 25 run of the real class).
    fn synced_data_chain(
        &mut self,
        env: &mut JNIEnv,
        class: &JObject,
    ) -> Result<Option<Vec<String>>, Fail> {
        let mut chain = Vec::new();
        let mut current = env.new_local_ref(class)?;
        loop {
            let name: JString = env
                .call_method(&current, "getName", "()Ljava/lang/String;", &[])?
                .l()?
                .into();
            let dotted: String = env.get_string(&name)?.into();
            if dotted == "java.lang.Object" {
                return Ok((!chain.is_empty()).then_some(chain));
            }
            let tainted = env
                .call_static_method(
                    "decaf/rt/GameMixins",
                    "syncedData",
                    "(Ljava/lang/String;)Z",
                    &[JValue::Object(&name)],
                )?
                .z()?;
            if tainted {
                return Ok(None);
            }
            chain.push(dotted.replace('.', "/"));
            current = env
                .call_method(&current, "getSuperclass", "()Ljava/lang/Class;", &[])?
                .l()?;
            if current.is_null() {
                return Ok(None);
            }
        }
    }

    /// The id `ClassTreeIdRegistry.define(class)` takes, taken in the host's registry, when the
    /// checks in the module docs hold; `None` (no id taken) otherwise.
    fn define_data_id(
        &mut self,
        env: &mut JNIEnv,
        class: &JObject,
        serializer: &JObject,
    ) -> Result<Option<u16>, Fail> {
        // A null serializer throws from `createAccessor`, after the id is taken.
        if serializer.is_null() || !self.is_instance_of(env, serializer, SERIALIZER)? {
            return Ok(None);
        }
        let caller = env
            .call_static_method(
                "decaf/rt/GameMixins",
                "syncedDataCaller",
                "()Ljava/lang/Class;",
                &[],
            )?
            .l()?;
        if caller.is_null() || !env.is_same_object(&caller, class)? {
            return Ok(None);
        }
        let Some(chain) = self.synced_data_chain(env, class)? else {
            return Ok(None);
        };
        self.refuse_placeholder_object(env, serializer, SERIALIZER_DESC)?;
        Ok(self.backend.host().take_entity_data_id(&chain))
    }

    /// The models of this module (plus `block_entities` and `entity_builder` models on the
    /// pinned Fabric surface). On the pinned surface a `defineId` call they do not answer is
    /// counted here (review P2-1): passed on, it would reach the host's older
    /// `entity_registration::define_id`, which answers an approximate id without counting.
    pub(super) fn entity_data_answer<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        route: &Route,
        receiver: Option<&Value>,
        recv: &JObject,
        args: Option<&JObjectArray>,
    ) -> Result<Option<Produced<'l>>, Fail> {
        let mut diagnosed = false;
        if let Some(refusals) = &mut self.entity_refusals
            && route.member.owner == ENTITY_BUILDER
            && matches!(route.member.name.as_str(), "of" | "createNothing" | "build")
        {
            refusals.begin();
            diagnosed = true;
        }
        let answer = self.entity_data_call(env, route, receiver, recv, args);
        if diagnosed
            && matches!(
                answer,
                Err(Fail::Counted | Fail::Placeholder(_) | Fail::Refuse(_))
            )
        {
            if is_entity_build(&route.member) {
                self.record_entity_build_refusal(env, &route.member, receiver, args);
            } else {
                self.record_entity_refusal(env, &route.member);
            }
        }
        if is_entity_build(&route.member)
            && matches!(
                answer,
                Err(Fail::Counted | Fail::Placeholder(_) | Fail::Refuse(_))
            )
        {
            self.note_refused_build_key(env, receiver, args);
        }
        // A gate or an operand can refuse `requiredFeatures` before `StdHost` sees it. An exact
        // Java throw or a class initialization retry leaves the builder as it was.
        if matches!(
            answer,
            Err(Fail::Counted | Fail::Placeholder(_) | Fail::Refuse(_))
        ) && let Some(receiver) = receiver
        {
            self.backend
                .host()
                .forget_refused_entity_features(&route.member, receiver);
        }
        answer
    }

    /// The game ran a `build` that was refused here, and made its loot table key. The
    /// refusal stands whatever this finds.
    fn note_refused_build_key(
        &mut self,
        env: &mut JNIEnv,
        receiver: Option<&Value>,
        args: Option<&JObjectArray>,
    ) {
        let unknown = Value::Ref(None);
        let receiver = receiver.unwrap_or(&unknown);
        if self.backend.host().entity_build_without_loot(receiver) {
            return;
        }
        let mut key = None;
        if let Some(args) = args.filter(|args| !args.is_null())
            && !env.exception_check().unwrap_or(true)
        {
            if placeholder_key(env, Some(args)) == Some(false) {
                key = env
                    .get_object_array_element(args, 0)
                    .map_err(Fail::from)
                    .and_then(|key| self.decode_value(env, &key, RESOURCE_KEY_DESC))
                    .ok();
            }
            block_entities::clear_pending_exception(env);
        }
        // The game throws for a null key before it makes another.
        if matches!(key, Some(Value::Ref(None))) {
            return;
        }
        let host = self.backend.host();
        match key.and_then(|key| host.entity_build_loot_key(receiver, &key)) {
            Some(loot) => host.note_unseen_resource_key(&loot),
            // Its name is a part of the loot table's, which is then unknown as well.
            None => host.note_unnamed_resource_key(),
        }
    }

    fn entity_data_call<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        route: &Route,
        receiver: Option<&Value>,
        recv: &JObject,
        args: Option<&JObjectArray>,
    ) -> Result<Option<Produced<'l>>, Fail> {
        let r = &route.member;
        let mut edits = FactoryEdits::default();
        if needs_boxed_route(r) {
            if let Some(check) = block_entities::selection_refusal(env) {
                return self.refuse_entity_call(r, check, None);
            }
            if !block_entities::owner_known(env, &r.owner) {
                return self.refuse_entity_call(r, "owner_unknown", Some(&r.owner));
            }
            if self.backend.host().entity_mixins(&r.owner).is_none() {
                return self.refuse_entity_call(r, "host_selection_unknown", Some(&r.owner));
            }
            for &owner in crate::runtime::entity_builder::entity_companions(r) {
                if owner == ENTITY_TYPE && is_entity_build(r) {
                    let candidate = self.backend.session().enter().entity_type_edit(r);
                    if let Some(proof) = candidate {
                        if !self.entity_types_open() {
                            return self.refuse_entity_call(r, "registry_phase", Some(owner));
                        }
                        for class in proof.dependencies() {
                            if !block_entities::owner_known(env, class)
                                || self.mixin_targeted(env, &[class])?
                            {
                                return self.refuse_entity_call(
                                    r,
                                    "product_dependency",
                                    Some(class),
                                );
                            }
                        }
                        if !block_entities::verified_entity_type_edit(
                            env,
                            self.session_id,
                            self.backend.host(),
                            &proof,
                        ) {
                            return self.refuse_entity_call(
                                r,
                                "product_bytes_unverified",
                                Some(owner),
                            );
                        }
                        edits.entity_type = Some(proof);
                        continue;
                    }
                }
                // This one also answers for a class whose Mixins a plugin decided uncertainly.
                let helper = self.backend.session().enter().factory_helper_edit(r, owner);
                if let Some(mut edit) = helper {
                    if let Some((check, class)) = self.helper_refusal(env, &mut edit)? {
                        return self.refuse_entity_call(r, check, Some(class));
                    }
                    edits.helpers.push(edit);
                    continue;
                }
                if !block_entities::owner_known(env, owner) {
                    return self.refuse_entity_call(r, "owner_unknown", Some(owner));
                }
                let targeted = self.mixin_targeted(env, &[owner])?;
                if !targeted && !self.backend.host().entity_owner_hooked(owner) {
                    continue;
                }
                if owner != MOB_CATEGORY || !targeted {
                    let check = if targeted {
                        "mixin_targeted"
                    } else {
                        "host_selection_hooked"
                    };
                    return self.refuse_entity_call(r, check, Some(owner));
                }
                match self.live_category_edit(env, r, &mut edits.helpers)? {
                    Ok(edit) => edits.category = Some(edit),
                    Err((check, class)) => {
                        return self.refuse_entity_call(r, check, Some(&class));
                    }
                }
            }
        }
        if block_entities::is_owner(&route.member.owner)
            && let Some(answer) = self.block_entity_answer(env, route, receiver, recv, args)?
        {
            return Ok(Some(answer));
        }
        if let Some(answer) = self.entity_builder_answer(env, route, receiver, recv, args, edits)? {
            return Ok(Some(answer));
        }
        if let Some(answer) = self.value_serializer_answer(env, route, recv, args)? {
            return Ok(Some(answer));
        }
        let define = r.owner == SYNCHED
            && r.name == "defineId"
            && self.facts.pinned_fabric_surface()
            && self.routes.uses_facts(&self.facts);
        let answer = self.entity_data_model(env, route, receiver, recv, args)?;
        if answer.is_none() && define {
            self.backend.host_calls += 1;
            self.backend
                .model_context()
                .record_unknown_host_call(r)
                .map_err(native_fail)?;
            return Err(Fail::Counted);
        }
        Ok(answer)
    }

    /// The proof for the Mixins on `MobCategory`, checked live for one call `r` of a factory. The
    /// proofs of the classes it depends on go to `helpers`. `Err` is the first check that fails
    /// and the class it is about.
    fn live_category_edit(
        &mut self,
        env: &mut JNIEnv,
        r: &MethodRef,
        helpers: &mut Vec<HelperEdit>,
    ) -> Result<Result<CategoryCapacityEdit, (&'static str, String)>, Fail> {
        let owner = MOB_CATEGORY;
        let Some(edit) = self.backend.session().enter().category_capacity_edit(r) else {
            let check = match self.backend.host().entity_mixins(owner) {
                None => "host_selection_unknown",
                Some([_]) => "capacity_edit_unproven",
                Some(_) => "capacity_edit_not_single",
            };
            return Ok(Err((check, owner.to_owned())));
        };
        for dependency in edit.initialization_dependencies() {
            let helper = self
                .backend
                .session()
                .enter()
                .factory_helper_edit(r, dependency);
            if let Some(mut helper) = helper {
                if let Some((check, class)) = self.helper_refusal(env, &mut helper)? {
                    return Ok(Err((check, class.to_owned())));
                }
                helpers.push(helper);
                continue;
            }
            if !block_entities::owner_known(env, dependency)
                || self.mixin_targeted(env, &[dependency])?
            {
                return Ok(Err(("capacity_dependency", dependency.to_owned())));
            }
        }
        if !block_entities::verified_category_capacity(
            env,
            self.session_id,
            self.backend.host(),
            &edit,
            helpers,
        ) {
            return Ok(Err(("capacity_bytes_unverified", owner.to_owned())));
        }
        Ok(Ok(edit))
    }

    /// The proof that the launch's Mixins add constants to `MobCategory` and change nothing else
    /// its initializer does: the one both factories need, checked the same way. `Ok(None)` when no
    /// Mixin is on the enum, or the proven ones add no constant. `Err` is the first check that
    /// fails and the class it is about, as for a factory.
    pub(crate) fn category_extension(
        &mut self,
        env: &mut JNIEnv,
    ) -> Result<Option<CategoryCapacityEdit>, (&'static str, String)> {
        let mut check = || -> Result<Result<Option<CategoryCapacityEdit>, _>, Fail> {
            if !self.mixin_targeted(env, &[MOB_CATEGORY])? {
                return Ok(Ok(None));
            }
            // Eight constants, in the order the overlay keeps, are the pinned surface's.
            if !self.facts.pinned_fabric_surface() || !self.routes.uses_facts(&self.facts) {
                return Ok(Err(("surface_unpinned", MOB_CATEGORY.to_owned())));
            }
            self.ensure_models_bound()?;
            if !block_entities::owner_known(env, MOB_CATEGORY) {
                return Ok(Err(("owner_unknown", MOB_CATEGORY.to_owned())));
            }
            let edit = self.live_category_edit(env, &category_factory(), &mut Vec::new())?;
            Ok(edit.map(|edit| edit.enum_extension().is_some().then_some(edit)))
        };
        let checked = check();
        checked.unwrap_or_else(|_| {
            block_entities::clear_pending_exception(env);
            Err(("query_failed", MOB_CATEGORY.to_owned()))
        })
    }

    /// Model the constants of `edit`, which the JVM's `MobCategory` now has.
    pub(crate) fn extend_categories(&mut self, edit: &CategoryCapacityEdit) -> bool {
        self.backend
            .host()
            .extend_categories(&category_factory(), edit)
    }

    /// The first live check of a [`HelperEdit`] that fails, and the class it is about.
    pub(super) fn helper_refusal(
        &mut self,
        env: &mut JNIEnv,
        edit: &mut HelperEdit,
    ) -> Result<Option<(&'static str, &'static str)>, Fail> {
        if let Some(check) = helper_phase_refusal(edit, self.entity_types_open()) {
            return Ok(Some((check, edit.owner())));
        }
        for class in edit.dependencies() {
            if !block_entities::owner_known(env, class) || self.mixin_targeted(env, &[class])? {
                return Ok(Some(("helper_dependency", class)));
            }
        }
        let verified =
            block_entities::verified_helper_edit(env, self.session_id, self.backend.host(), edit);
        if !verified {
            return Ok(Some(("helper_bytes_unverified", edit.owner())));
        }
        if let Some(pair) = edit.pair() {
            if !block_entities::verified_shared_vote(
                env,
                self.session_id,
                self.backend.host(),
                pair,
            ) {
                return Ok(Some(("helper_votes_unproven", edit.owner())));
            }
            edit.set_pair_shares_vote();
        }
        Ok(None)
    }

    fn entity_data_model<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        route: &Route,
        receiver: Option<&Value>,
        recv: &JObject,
        args: Option<&JObjectArray>,
    ) -> Result<Option<Produced<'l>>, Fail> {
        let r = &route.member;
        let owner = r.owner.as_str();
        if !matches!(owner, SYNCHED | ACCESSOR | SERIALIZER)
            || !self.facts.pinned_fabric_surface()
            || !self.routes.uses_facts(&self.facts)
        {
            return Ok(None);
        }
        if owner == SYNCHED && r.name != "defineId"
            || owner == SERIALIZER && r.name != "createAccessor"
        {
            return Ok(None);
        }
        if !self.entity_data_surface(env)? {
            return Ok(None);
        }
        // A selected game-target mixin on any class whose 26.3 bytecode these answers stand for
        // leaves the call unanswered: passed on to the host, or for `defineId` counted by
        // `entity_data_answer`, after the class's pool is marked unknown below. `createAccessor` is an interface call resolved on
        // the serializer object's own class chain: that chain is checked (`targeted_type`) where
        // the serializer is known. `EntityDataSerializers` is none of these: its constants are
        // objects the JVM handed the mod, and `defineId` never reaches the class.
        let mut targeted =
            self.mixin_targeted(env, &[SYNCHED, ACCESSOR, SERIALIZER, ID_REGISTRY])?;
        if owner == SERIALIZER {
            targeted |= targeted_type(env, recv)?;
        }
        if targeted && owner != SYNCHED {
            return Ok(None);
        }
        let args = args.filter(|a| !a.is_null());
        let arity = args.map_or(Ok(0), |a| env.get_array_length(a))? as usize;
        let desc = r.descriptor.as_str();
        if owner == SYNCHED {
            if route.kind != RouteKind::Static || !recv.is_null() || desc != DEFINE_ID || arity != 2
            {
                return Ok(None);
            }
            let args = args.unwrap();
            let class = env.get_object_array_element(args, 0)?;
            let serializer = env.get_object_array_element(args, 1)?;
            // A null class throws in the registry before any id is taken; counted.
            if class.is_null() || !self.is_instance_of(env, &class, "java/lang/Class")? {
                return Ok(None);
            }
            let name: JString = env
                .call_method(&class, "getName", "()Ljava/lang/String;", &[])?
                .l()?
                .into();
            let name = String::from(env.get_string(&name)?).replace('.', "/");
            // From here the real registry takes an id for `class` whatever happens next, so a
            // call not answered leaves its pool unknown.
            let answer = if targeted || targeted_type(env, &serializer)? {
                Ok(None)
            } else {
                self.define_data_id(env, &class, &serializer)
            };
            let id = match answer {
                Ok(Some(id)) => id,
                other => {
                    self.backend.host().forget_entity_data_ids(&name);
                    return other.map(|_| None);
                }
            };
            self.backend.host_calls += 1;
            if id > 254 {
                return Err(Fail::Throw {
                    class: "java/lang/IllegalArgumentException".into(),
                    message: Some(format!("Data value id is too big with {id}! (Max is 254)")),
                });
            }
            return Ok(Some(Produced::EntityData(Call::CreateAccessor {
                serializer,
                id: i32::from(id),
            })));
        }
        if route.kind != RouteKind::Virtual || recv.is_null() {
            return Ok(None);
        }
        let answer = if owner == SERIALIZER {
            // Reaching this route means the receiver's class inherits the default (or calls it
            // with `EntityDataSerializer.super`): its body is exact for any serializer.
            if desc != format!("(I)L{ACCESSOR};")
                || arity != 1
                || !self.is_instance_of(env, recv, SERIALIZER)?
            {
                return Ok(None);
            }
            self.refuse_placeholder_object(env, recv, SERIALIZER_DESC)?;
            let id = self.record_operand(env, args.unwrap(), 0, "I")?.i()?;
            Produced::EntityData(Call::NewAccessor {
                serializer: env.new_local_ref(recv)?,
                id,
            })
        } else {
            let Some(receiver) = receiver else {
                return Ok(None);
            };
            if !java_allocated(receiver) || !self.is_instance_of(env, recv, ACCESSOR)? {
                return Ok(None);
            }
            let Some(id) = self
                .handles
                .id(receiver)
                .filter(|id| self.handles.java_origin(*id))
            else {
                return Ok(None);
            };
            let made = self.handles.record(id) == item_values::kind::ACCESSOR;
            let name = r.name.as_str();
            if route.is_constructor {
                if self.handles.record(id) != 0 || desc != ACCESSOR_CTOR || arity != 2 {
                    return Ok(None);
                }
                let args = args.unwrap();
                let index = self.record_operand(env, args, 0, "I")?;
                let serializer = self.record_operand(env, args, 1, SERIALIZER_DESC)?;
                env.set_field(recv, "id", "I", index.borrow())?;
                env.set_field(recv, "serializer", SERIALIZER_DESC, serializer.borrow())?;
                self.handles.mark_record(id, item_values::kind::ACCESSOR);
                Produced::Value(Value::Void, Arc::clone(&route.result))
            } else if !made || arity > 1 {
                return Ok(None);
            } else if name == "id" && desc == "()I" && arity == 0 {
                item_values::read_field(env, recv, "id", "I", route)?
            } else if name == "hashCode" && desc == "()I" && arity == 0 {
                // `return this.id;`
                item_values::read_field(env, recv, "id", "I", route)?
            } else if name == "serializer" && desc == format!("(){SERIALIZER_DESC}") && arity == 0 {
                item_values::read_field(env, recv, "serializer", SERIALIZER_DESC, route)?
            } else if name == "equals" && desc == "(Ljava/lang/Object;)Z" && arity == 1 {
                // `this == o || o != null && getClass() == o.getClass() && id == o.id`; the class
                // is final, so the class test is `instanceof`.
                let other = env.get_object_array_element(args.unwrap(), 0)?;
                let equal = if env.is_same_object(recv, &other)? {
                    true
                } else if other.is_null() || !self.is_instance_of(env, &other, ACCESSOR)? {
                    false
                } else {
                    let value = self.decode_value(env, &other, &format!("L{ACCESSOR};"))?;
                    let ours = self
                        .handles
                        .id(&value)
                        .filter(|o| self.handles.java_origin(*o))
                        .is_some_and(|o| self.handles.record(o) == item_values::kind::ACCESSOR);
                    if !ours {
                        return Ok(None);
                    }
                    env.get_field(recv, "id", "I")?.i()? == env.get_field(&other, "id", "I")?.i()?
                };
                Produced::Value(Value::Int(i32::from(equal)), Arc::clone(&route.result))
            } else {
                return Ok(None);
            }
        };
        self.backend.host_calls += 1;
        Ok(Some(answer))
    }
}

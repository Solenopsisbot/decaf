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
//! For `EntityType$Builder` / `EntityType` / `EntityDimensions` / `EntityAttachment`:
//! * Any selected unverified Mixin targeting `EntityType$Builder` causes all builder calls to
//!   count (`Fail::Counted`) rather than falling through to the host's uncounted builder model.
//!   Only the SHA-256-pinned Fabric API `EntityTypeBuilderMixin` (`75466f...`), which is a no-op
//!   for vanilla `EntityType$Builder` chains, is accepted when `selectedGameHooks` is complete.
//! * Any selected Mixin targeting `EntityType` causes all `EntityType` getters to count.
//! * Any selected Mixin targeting `EntityDimensions` / `EntityAttachment` / `EntityAttachments`
//!   causes calls on that class to count.
//! * Varargs (`passengerAttachments(float...)`, `passengerAttachments(Vec3...)`,
//!   `requiredFeatures(FeatureFlag...)`), `Vec3` coordinates, null-argument `NullPointerException`s,
//!   placeholder checks, and `getDefaultLootTable()` are marshalled cleanly across JNI.
use super::*;
use horizon_native_java::MethodRef;

const SYNCHED: &str = "net/minecraft/network/syncher/SynchedEntityData";
const ACCESSOR: &str = "net/minecraft/network/syncher/EntityDataAccessor";
const SERIALIZER: &str = "net/minecraft/network/syncher/EntityDataSerializer";
const SERIALIZER_DESC: &str = "Lnet/minecraft/network/syncher/EntityDataSerializer;";
const DEFINE_ID: &str = "(Ljava/lang/Class;Lnet/minecraft/network/syncher/EntityDataSerializer;)Lnet/minecraft/network/syncher/EntityDataAccessor;";
const ACCESSOR_CTOR: &str = "(ILnet/minecraft/network/syncher/EntityDataSerializer;)V";
const ID_REGISTRY: &str = "net/minecraft/util/ClassTreeIdRegistry";

const ENTITY_BUILDER: &str = "net/minecraft/world/entity/EntityType$Builder";
const ENTITY_TYPE: &str = "net/minecraft/world/entity/EntityType";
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
const RESOURCE_KEY_DESC: &str = "Lnet/minecraft/resources/ResourceKey;";
const TAG_KEY_DESC: &str = "Lnet/minecraft/tags/TagKey;";
const MOB_CATEGORY_DESC: &str = "Lnet/minecraft/world/entity/MobCategory;";
const ENTITY_FACTORY_DESC: &str = "Lnet/minecraft/world/entity/EntityType$EntityFactory;";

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
    /// `Optional.of(value)` for `EntityType.getDefaultLootTable()`.
    OptionalOf { value: JObject<'l> },
    /// `Optional.empty()` for `EntityType.getDefaultLootTable()` after `noLootTable()`.
    OptionalEmpty,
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
            Self::OptionalOf { value } => Ok(env
                .call_static_method(
                    "java/util/Optional",
                    "of",
                    "(Ljava/lang/Object;)Ljava/util/Optional;",
                    &[JValue::Object(&value)],
                )?
                .l()?),
            Self::OptionalEmpty => Ok(env
                .call_static_method("java/util/Optional", "empty", "()Ljava/util/Optional;", &[])?
                .l()?),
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

fn is_entity_type_modeled_getter(name: &str, desc: &str) -> bool {
    matches!(
        (name, desc),
        (
            "canSerialize"
                | "canSummon"
                | "fireImmune"
                | "canSpawnFarFromPlayer"
                | "isAllowedInPeaceful"
                | "trackDeltas"
                | "hasUpdateInterval"
                | "onlyOpCanSetNbt",
            "()Z"
        ) | ("clientTrackingRange" | "updateInterval", "()I")
            | ("getWidth" | "getHeight", "()F")
            | (
                "getDimensions",
                "()Lnet/minecraft/world/entity/EntityDimensions;"
            )
            | ("getDefaultLootTable", "()Ljava/util/Optional;")
            | (
                "requiredFeatures",
                "()Lnet/minecraft/world/flag/FeatureFlagSet;"
            )
            | (
                "getDescriptionId" | "toShortString" | "toString",
                "()Ljava/lang/String;"
            )
            | ("getCategory", "()Lnet/minecraft/world/entity/MobCategory;")
            | (
                "getKey",
                "(Lnet/minecraft/world/entity/EntityType;)Lnet/minecraft/resources/Identifier;"
            )
    )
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

    fn count_entity_call(&mut self, r: &MethodRef) -> Result<(), Fail> {
        self.backend.host_calls += 1;
        self.backend
            .model_context()
            .record_unknown_host_call(r)
            .map_err(native_fail)?;
        Err(Fail::Counted)
    }

    /// Extract `(x, y, z)` from either a host `GameValue` `Vec3` (`client/vec3/...` or `vec3/...`)
    /// or a JVM `Vec3` instance whose `x`, `y`, `z` fields are directly readable.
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
        if java_allocated(&val) {
            let x = env.get_field(obj, "x", "D")?.d()?;
            let y = env.get_field(obj, "y", "D")?.d()?;
            let z = env.get_field(obj, "z", "D")?.d()?;
            return Ok(Some([x, y, z]));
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

    fn entity_builder_answer<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        route: &Route,
        receiver: Option<&Value>,
        recv: &JObject,
        args: Option<&JObjectArray>,
    ) -> Result<Option<Produced<'l>>, Fail> {
        let r = &route.member;
        let owner = r.owner.as_str();
        if !matches!(
            owner,
            ENTITY_BUILDER
                | ENTITY_TYPE
                | ENTITY_DIMENSIONS
                | ENTITY_ATTACHMENT
                | ENTITY_ATTACHMENTS
                | ENTITY_ATTACHMENTS_BUILDER
        ) || !self.facts.pinned_fabric_surface()
            || !self.routes.uses_facts(&self.facts)
        {
            return Ok(None);
        }
        let args = args.filter(|a| !a.is_null());
        let arity = args.map_or(Ok(0), |a| env.get_array_length(a))? as usize;
        let name = r.name.as_str();
        let desc = r.descriptor.as_str();

        // --- EntityDimensions / EntityAttachment / EntityAttachments ---
        if matches!(
            owner,
            ENTITY_DIMENSIONS | ENTITY_ATTACHMENT | ENTITY_ATTACHMENTS | ENTITY_ATTACHMENTS_BUILDER
        ) {
            if self.mixin_targeted(env, &[owner])? {
                self.count_entity_call(r)?;
            }
            if owner == ENTITY_DIMENSIONS {
                return self.entity_dimensions_answer(env, route, receiver, recv, args, arity);
            }
            return Ok(None);
        }

        // --- EntityType ---
        if owner == ENTITY_TYPE {
            let targeted = self.mixin_targeted(env, &[ENTITY_TYPE])?;
            if targeted && is_entity_type_modeled_getter(name, desc) {
                self.count_entity_call(r)?;
            }
            // Exact `getDimensions()` returning a real JVM `EntityDimensions` record.
            if !targeted
                && route.kind == RouteKind::Virtual
                && name == "getDimensions"
                && desc == format!("()L{ENTITY_DIMENSIONS};")
                && arity == 0
                && let Some(receiver) = receiver
                && self.backend.host().is_registered_entity_type(receiver)
            {
                if self.mixin_targeted(env, &[ENTITY_DIMENSIONS])? {
                    self.count_entity_call(r)?;
                }
                let Some((width, height, eye_height)) =
                    self.backend.host().entity_type_exact_dims(receiver)
                else {
                    self.count_entity_call(r)?;
                    unreachable!();
                };
                self.backend.host_calls += 1;
                return Ok(Some(Produced::EntityData(Call::NewDimensions {
                    width,
                    height,
                    eye_height,
                    fixed: false,
                    uncertain: false,
                    session: self.session_id,
                })));
            }
            // Exact `getDefaultLootTable()` on a registered built `EntityType` when untargeted.
            if !targeted
                && route.kind == RouteKind::Virtual
                && name == "getDefaultLootTable"
                && desc == "()Ljava/util/Optional;"
                && arity == 0
                && let Some(receiver) = receiver
                && self.backend.host().is_registered_entity_type(receiver)
            {
                let Some(loot) = self.backend.host().entity_type_default_loot_table(receiver)
                else {
                    self.count_entity_call(r)?;
                    unreachable!();
                };
                self.backend.host_calls += 1;
                return match loot {
                    None => Ok(Some(Produced::EntityData(Call::OptionalEmpty))),
                    Some(key_val) => {
                        let key_obj = self.encode_value(env, key_val, RESOURCE_KEY_DESC)?;
                        Ok(Some(Produced::EntityData(Call::OptionalOf {
                            value: key_obj,
                        })))
                    }
                };
            }
            return Ok(None);
        }

        // --- EntityType$Builder ---
        if self.mixin_targeted(env, &[ENTITY_BUILDER])?
            && !block_entities::verified_entity_builder_mixins(env, self.session_id)
        {
            self.count_entity_call(r)?;
        }

        if route.kind == RouteKind::Static && recv.is_null() {
            if name == "of" && arity == 2 {
                let args = args.unwrap();
                let factory = env.get_object_array_element(args, 0)?;
                let category = env.get_object_array_element(args, 1)?;
                if !factory.is_null() {
                    self.refuse_placeholder_object(env, &factory, ENTITY_FACTORY_DESC)?;
                }
                if category.is_null() {
                    // `null` MobCategory builders don't produce an `entity_registration` row
                    // recognized by `bridge/mod.rs`'s `is_built_entity_type` check: count honestly.
                    self.count_entity_call(r)?;
                }
                self.refuse_placeholder_object(env, &category, MOB_CATEGORY_DESC)?;
            } else if name == "createNothing" && arity == 1 {
                let category = env.get_object_array_element(args.unwrap(), 0)?;
                if category.is_null() {
                    self.count_entity_call(r)?;
                }
                self.refuse_placeholder_object(env, &category, MOB_CATEGORY_DESC)?;
            }
            return Ok(None);
        }

        if route.kind != RouteKind::Virtual || recv.is_null() {
            return Ok(None);
        }
        let Some(receiver) = receiver else {
            return Ok(None);
        };
        let ret_builder = format!("L{ENTITY_BUILDER};");

        match (name, desc, arity) {
            ("passengerAttachments", d, 1) if d == format!("([F){ret_builder}") => {
                let arr_obj = env.get_object_array_element(args.unwrap(), 0)?;
                if arr_obj.is_null() {
                    self.backend.host_calls += 1;
                    return Err(npe("Cannot read the array length because \"ys\" is null"));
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
                    Some(Err(err)) => Err(native_fail(err)),
                    None => Ok(None),
                }
            }
            ("passengerAttachments", d, 1) if d == format!("([{VEC3_DESC}){ret_builder}") => {
                let arr_obj = env.get_object_array_element(args.unwrap(), 0)?;
                if arr_obj.is_null() {
                    self.backend.host_calls += 1;
                    return Err(npe(
                        "Cannot read the array length because \"attachments\" is null",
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
                            self.count_entity_call(r)?;
                            unreachable!();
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
                    Some(Err(err)) => Err(native_fail(err)),
                    None => Ok(None),
                }
            }
            ("vehicleAttachment", d, 1) if d == format!("({VEC3_DESC}){ret_builder}") => {
                let vec = env.get_object_array_element(args.unwrap(), 0)?;
                let point = if vec.is_null() {
                    None
                } else {
                    let Some(coords) = self.extract_vec3_coords(env, &vec)? else {
                        self.count_entity_call(r)?;
                        unreachable!();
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
                    Some(Err(err)) => Err(native_fail(err)),
                    None => Ok(None),
                }
            }
            ("attach", d, 2) if d == format!("(L{ENTITY_ATTACHMENT};{VEC3_DESC}){ret_builder}") => {
                let args = args.unwrap();
                let att = env.get_object_array_element(args, 0)?;
                if att.is_null() {
                    self.backend.host_calls += 1;
                    return Err(npe(
                        "Cannot invoke \"java.lang.Enum.ordinal()\" because \"key\" is null",
                    ));
                }
                let Some(kind) = self.extract_attachment_kind(env, &att)? else {
                    self.count_entity_call(r)?;
                    unreachable!();
                };
                let vec = env.get_object_array_element(args, 1)?;
                let point = if vec.is_null() {
                    None
                } else {
                    let Some(coords) = self.extract_vec3_coords(env, &vec)? else {
                        self.count_entity_call(r)?;
                        unreachable!();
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
                    Some(Err(err)) => Err(native_fail(err)),
                    None => Ok(None),
                }
            }
            ("attach", d, 4) if d == format!("(L{ENTITY_ATTACHMENT};FFF){ret_builder}") => {
                let args = args.unwrap();
                let att = env.get_object_array_element(args, 0)?;
                if att.is_null() {
                    self.backend.host_calls += 1;
                    return Err(npe(
                        "Cannot invoke \"java.lang.Enum.ordinal()\" because \"key\" is null",
                    ));
                }
                let Some(kind) = self.extract_attachment_kind(env, &att)? else {
                    self.count_entity_call(r)?;
                    unreachable!();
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
                    Some(Err(err)) => Err(native_fail(err)),
                    None => Ok(None),
                }
            }
            ("requiredFeatures", d, 1) if d == format!("([{FEATURE_FLAG_DESC}){ret_builder}") => {
                let arr_obj = env.get_object_array_element(args.unwrap(), 0)?;
                if arr_obj.is_null() {
                    self.backend.host_calls += 1;
                    return Err(npe(
                        "Cannot read the array length because \"features\" is null",
                    ));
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
                match self
                    .backend
                    .host()
                    .entity_builder_required_features(receiver, &flags)
                {
                    Some(Ok(_)) => {
                        self.backend.host_calls += 1;
                        Ok(Some(Produced::GlobalObject(env.new_local_ref(recv)?)))
                    }
                    Some(Err(err)) => Err(native_fail(err)),
                    None => Ok(None),
                }
            }
            ("immuneTo", d, 1) if d == format!("({TAG_KEY_DESC}){ret_builder}") => {
                let tag = env.get_object_array_element(args.unwrap(), 0)?;
                if !tag.is_null() {
                    self.refuse_placeholder_object(env, &tag, TAG_KEY_DESC)?;
                }
                Ok(None)
            }
            ("build", d, 1) if d == format!("({RESOURCE_KEY_DESC})L{ENTITY_TYPE};") => {
                let key = env.get_object_array_element(args.unwrap(), 0)?;
                if key.is_null() {
                    self.backend.host_calls += 1;
                    return Err(npe(
                        "Cannot invoke \"net.minecraft.resources.ResourceKey.identifier()\" because \"key\" is null",
                    ));
                }
                self.refuse_placeholder_object(env, &key, RESOURCE_KEY_DESC)?;
                Ok(None)
            }
            _ => Ok(None),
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
            return Ok(None);
        }
        let Some(receiver) = receiver else {
            return Ok(None);
        };
        if route.kind != RouteKind::Virtual
            || !java_allocated(receiver)
            || !self.is_instance_of(env, recv, ENTITY_DIMENSIONS)?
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
        if !matches!(kind, KIND_DIMENSIONS | KIND_DIMENSIONS_UNCERTAIN) {
            return Ok(None);
        }
        let uncertain = kind == KIND_DIMENSIONS_UNCERTAIN;
        match (name, desc, arity) {
            ("width", "()F", 0) => {
                if uncertain {
                    self.count_entity_call(r)?;
                }
                self.backend.host_calls += 1;
                Ok(Some(item_values::read_field(
                    env, recv, "width", "F", route,
                )?))
            }
            ("height", "()F", 0) => {
                if uncertain {
                    self.count_entity_call(r)?;
                }
                self.backend.host_calls += 1;
                Ok(Some(item_values::read_field(
                    env, recv, "height", "F", route,
                )?))
            }
            ("eyeHeight", "()F", 0) => {
                if uncertain {
                    self.count_entity_call(r)?;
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
                if !tainted && factor == 1.0_f32 {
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
                    uncertain: tainted,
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
                if !tainted && wf == 1.0_f32 && hf == 1.0_f32 {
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
                    uncertain: tainted,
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
            _ => Ok(None),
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
        if block_entities::is_owner(&route.member.owner)
            && let Some(answer) = self.block_entity_answer(env, route, receiver, recv, args)?
        {
            return Ok(Some(answer));
        }
        if let Some(answer) = self.entity_builder_answer(env, route, receiver, recv, args)? {
            return Ok(Some(answer));
        }
        let r = &route.member;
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::facts::Facts;
    use horizon_native_java::StdHost;
    use std::path::PathBuf;

    #[test]
    fn modeled_entity_type_getters_cover_26_3_surface() {
        for (name, desc) in [
            ("canSerialize", "()Z"),
            ("canSummon", "()Z"),
            ("fireImmune", "()Z"),
            ("canSpawnFarFromPlayer", "()Z"),
            ("isAllowedInPeaceful", "()Z"),
            ("trackDeltas", "()Z"),
            ("hasUpdateInterval", "()Z"),
            ("onlyOpCanSetNbt", "()Z"),
            ("clientTrackingRange", "()I"),
            ("updateInterval", "()I"),
            ("getWidth", "()F"),
            ("getHeight", "()F"),
            (
                "getDimensions",
                "()Lnet/minecraft/world/entity/EntityDimensions;",
            ),
            ("getDefaultLootTable", "()Ljava/util/Optional;"),
            (
                "requiredFeatures",
                "()Lnet/minecraft/world/flag/FeatureFlagSet;",
            ),
            ("getDescriptionId", "()Ljava/lang/String;"),
            ("toShortString", "()Ljava/lang/String;"),
            ("toString", "()Ljava/lang/String;"),
            ("getCategory", "()Lnet/minecraft/world/entity/MobCategory;"),
        ] {
            assert!(
                is_entity_type_modeled_getter(name, desc),
                "missing {name}{desc}"
            );
        }
        assert!(!is_entity_type_modeled_getter("hashCode", "()I"));
        assert!(!is_entity_type_modeled_getter(
            "equals",
            "(Ljava/lang/Object;)Z"
        ));
        assert!(!is_entity_type_modeled_getter(
            "create",
            "(Lnet/minecraft/world/level/Level;Lnet/minecraft/world/entity/EntitySpawnReason;)Lnet/minecraft/world/entity/Entity;"
        ));
    }

    #[test]
    #[ignore = "requires pinned Fabric DECAF_MODMETA_SHIMS and DECAF_SCAN_LIBS_CP"]
    fn entity_type_builder_exact_mc26_3_taint_mixins_and_registry() {
        let probe = (
            "testprobe/EntityProbe.java",
            r#"
package testprobe;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.entity.EntityType;
public final class EntityProbe {
    public static EntityType.EntityFactory<Entity> factory() {
        return (type, level) -> null;
    }
}
"#,
        );
        let Some((vm, out)) = super::block_entities::tests::pinned_vm_for_test(
            "bridge::entity_data::tests::entity_type_builder_exact_mc26_3_taint_mixins_and_registry",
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
                    "testprobe/EntityProbe",
                    "factory",
                    format!("(){ENTITY_FACTORY_DESC}"),
                    &[],
                )
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            let monster = env
                .get_static_field("net/minecraft/world/entity/MobCategory", "MONSTER", MOB_CATEGORY_DESC)
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            let misc = env
                .get_static_field("net/minecraft/world/entity/MobCategory", "MISC", MOB_CATEGORY_DESC)
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            let warden_chest = env
                .get_static_field(ENTITY_ATTACHMENT, "WARDEN_CHEST", format!("L{ENTITY_ATTACHMENT};"))
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            let vanilla_flag = env
                .call_static_method(
                    "net/minecraft/world/flag/FeatureFlags",
                    "$decaf$get$VANILLA",
                    format!("(){FEATURE_FLAG_DESC}"),
                    &[],
                )
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            let registry_key = env
                .call_static_method(
                    "net/minecraft/core/registries/Registries",
                    "$decaf$get$ENTITY_TYPE",
                    format!("(){RESOURCE_KEY_DESC}"),
                    &[],
                )
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            let registry = env
                .call_static_method(
                    "net/minecraft/core/registries/BuiltInRegistries",
                    "$decaf$get$ENTITY_TYPE",
                    "()Lnet/minecraft/core/DefaultedRegistry;",
                    &[],
                )
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;

            fn make_id_and_key<'l>(
                env: &mut JNIEnv<'l>,
                registry_key: &JObject,
                raw: &str,
            ) -> Result<(JObject<'l>, JObject<'l>), String> {
                let s = env.new_string(raw).unwrap();
                let id = env
                    .call_static_method(
                        "net/minecraft/resources/Identifier",
                        "parse",
                        "(Ljava/lang/String;)Lnet/minecraft/resources/Identifier;",
                        &[JValue::Object(&s)],
                    )
                    .and_then(|v| v.l())
                    .map_err(|_| crate::java_error(env))?;
                let key = env
                    .call_static_method(
                        "net/minecraft/resources/ResourceKey",
                        "create",
                        "(Lnet/minecraft/resources/ResourceKey;Lnet/minecraft/resources/Identifier;)Lnet/minecraft/resources/ResourceKey;",
                        &[JValue::Object(registry_key), JValue::Object(&id)],
                    )
                    .and_then(|v| v.l())
                    .map_err(|_| crate::java_error(env))?;
                Ok((id, key))
            }

            let ret_b = format!("L{ENTITY_BUILDER};");
            let builder = env
                .call_static_method(
                    ENTITY_BUILDER,
                    "of",
                    format!("({ENTITY_FACTORY_DESC}{MOB_CATEGORY_DESC}){ret_b}"),
                    &[JValue::Object(&factory), JValue::Object(&monster)],
                )
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;

            // 1. Null-argument edge NPEs on `EntityType$Builder`.
            assert!(
                env.call_method(
                    &builder,
                    "build",
                    format!("({RESOURCE_KEY_DESC})L{ENTITY_TYPE};"),
                    &[JValue::Object(&JObject::null())],
                )
                .is_err()
            );
            assert!(crate::java_error(env).contains("NullPointerException"));
            assert!(
                env.call_method(
                    &builder,
                    "passengerAttachments",
                    format!("([F){ret_b}"),
                    &[JValue::Object(&JObject::null())],
                )
                .is_err()
            );
            assert!(crate::java_error(env).contains("NullPointerException"));
            assert!(
                env.call_method(
                    &builder,
                    "requiredFeatures",
                    format!("([{FEATURE_FLAG_DESC}){ret_b}"),
                    &[JValue::Object(&JObject::null())],
                )
                .is_err()
            );
            assert!(crate::java_error(env).contains("NullPointerException"));
            assert!(
                env.call_method(
                    &builder,
                    "attach",
                    format!("(L{ENTITY_ATTACHMENT};FFF){ret_b}"),
                    &[
                        JValue::Object(&JObject::null()),
                        JValue::Float(0.0),
                        JValue::Float(1.0),
                        JValue::Float(0.0),
                    ],
                )
                .is_err()
            );
            assert!(crate::java_error(env).contains("NullPointerException"));

            // 2. Full MC 26.3 fluent builder chain.
            let ys = env.new_float_array(2).map_err(|_| crate::java_error(env))?;
            env.set_float_array_region(&ys, 0, &[1.2_f32, 2.0_f32])
                .map_err(|_| crate::java_error(env))?;
            let flag_cls = env.find_class(FEATURE_FLAG).map_err(|_| crate::java_error(env))?;
            let flags = env
                .new_object_array(1, &flag_cls, &vanilla_flag)
                .map_err(|_| crate::java_error(env))?;

            let _ = env.call_method(&builder, "sized", format!("(FF){ret_b}"), &[JValue::Float(0.75), JValue::Float(2.25)]).map_err(|_| crate::java_error(env))?;
            let _ = env.call_method(&builder, "spawnDimensionsScale", format!("(F){ret_b}"), &[JValue::Float(1.5)]).map_err(|_| crate::java_error(env))?;
            let _ = env.call_method(&builder, "eyeHeight", format!("(F){ret_b}"), &[JValue::Float(1.9)]).map_err(|_| crate::java_error(env))?;
            let _ = env.call_method(&builder, "passengerAttachments", format!("([F){ret_b}"), &[JValue::Object(&ys)]).map_err(|_| crate::java_error(env))?;
            let _ = env.call_method(&builder, "ridingOffset", format!("(F){ret_b}"), &[JValue::Float(-0.35)]).map_err(|_| crate::java_error(env))?;
            let _ = env.call_method(&builder, "nameTagOffset", format!("(F){ret_b}"), &[JValue::Float(2.5)]).map_err(|_| crate::java_error(env))?;
            let _ = env.call_method(&builder, "attach", format!("(L{ENTITY_ATTACHMENT};FFF){ret_b}"), &[JValue::Object(&warden_chest), JValue::Float(0.0), JValue::Float(1.1), JValue::Float(0.0)]).map_err(|_| crate::java_error(env))?;
            let _ = env.call_method(&builder, "fireImmune", format!("(){ret_b}"), &[]).map_err(|_| crate::java_error(env))?;
            let _ = env.call_method(&builder, "noSummon", format!("(){ret_b}"), &[]).map_err(|_| crate::java_error(env))?;
            let _ = env.call_method(&builder, "noSave", format!("(){ret_b}"), &[]).map_err(|_| crate::java_error(env))?;
            let _ = env.call_method(&builder, "canSpawnFarFromPlayer", format!("(){ret_b}"), &[]).map_err(|_| crate::java_error(env))?;
            let _ = env.call_method(&builder, "clientTrackingRange", format!("(I){ret_b}"), &[JValue::Int(12)]).map_err(|_| crate::java_error(env))?;
            let _ = env.call_method(&builder, "updateInterval", format!("(I){ret_b}"), &[JValue::Int(7)]).map_err(|_| crate::java_error(env))?;
            let _ = env.call_method(&builder, "notInPeaceful", format!("(){ret_b}"), &[]).map_err(|_| crate::java_error(env))?;
            let _ = env.call_method(&builder, "dontTrackDeltas", format!("(){ret_b}"), &[]).map_err(|_| crate::java_error(env))?;
            let _ = env.call_method(&builder, "requiredFeatures", format!("([{FEATURE_FLAG_DESC}){ret_b}"), &[JValue::Object(&flags)]).map_err(|_| crate::java_error(env))?;

            let (golem_id, golem_key) = make_id_and_key(env, &registry_key, "demo:golem")?;
            let built = env
                .call_method(
                    &builder,
                    "build",
                    format!("({RESOURCE_KEY_DESC})L{ENTITY_TYPE};"),
                    &[JValue::Object(&golem_key)],
                )
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;

            let registered = env
                .call_static_method(
                    "net/minecraft/core/Registry",
                    "register",
                    "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/Identifier;Ljava/lang/Object;)Ljava/lang/Object;",
                    &[JValue::Object(&registry), JValue::Object(&golem_id), JValue::Object(&built)],
                )
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            assert!(env.is_same_object(&registered, &built).unwrap());

            // Verify every exact getter with 0 unknown host calls.
            assert!(!env.call_method(&registered, "canSerialize", "()Z", &[]).unwrap().z().unwrap());
            assert!(!env.call_method(&registered, "canSummon", "()Z", &[]).unwrap().z().unwrap());
            assert!(env.call_method(&registered, "fireImmune", "()Z", &[]).unwrap().z().unwrap());
            assert!(env.call_method(&registered, "canSpawnFarFromPlayer", "()Z", &[]).unwrap().z().unwrap());
            assert!(!env.call_method(&registered, "isAllowedInPeaceful", "()Z", &[]).unwrap().z().unwrap());
            assert!(!env.call_method(&registered, "trackDeltas", "()Z", &[]).unwrap().z().unwrap());
            assert!(!env.call_method(&registered, "onlyOpCanSetNbt", "()Z", &[]).unwrap().z().unwrap());
            assert_eq!(env.call_method(&registered, "clientTrackingRange", "()I", &[]).unwrap().i().unwrap(), 12);
            assert_eq!(env.call_method(&registered, "updateInterval", "()I", &[]).unwrap().i().unwrap(), 7);
            assert!(env.call_method(&registered, "hasUpdateInterval", "()Z", &[]).unwrap().z().unwrap());
            assert_eq!(env.call_method(&registered, "getWidth", "()F", &[]).unwrap().f().unwrap(), 0.75_f32);
            assert_eq!(env.call_method(&registered, "getHeight", "()F", &[]).unwrap().f().unwrap(), 2.25_f32);
            let dims = env
                .call_method(&registered, "getDimensions", format!("()L{ENTITY_DIMENSIONS};"), &[])
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            assert_eq!(env.call_method(&dims, "width", "()F", &[]).unwrap().f().unwrap(), 0.75_f32);
            assert_eq!(env.call_method(&dims, "height", "()F", &[]).unwrap().f().unwrap(), 2.25_f32);
            assert_eq!(env.call_method(&dims, "eyeHeight", "()F", &[]).unwrap().f().unwrap(), 1.9_f32);
            assert!(!env.call_method(&dims, "fixed", "()Z", &[]).unwrap().z().unwrap());
            let desc_id: JString = env
                .call_method(&registered, "getDescriptionId", "()Ljava/lang/String;", &[])
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?
                .into();
            assert_eq!(String::from(env.get_string(&desc_id).unwrap()), "entity.demo.golem");
            let short_str: JString = env
                .call_method(&registered, "toShortString", "()Ljava/lang/String;", &[])
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?
                .into();
            assert_eq!(String::from(env.get_string(&short_str).unwrap()), "golem");
            let loot = env
                .call_method(&registered, "getDefaultLootTable", "()Ljava/util/Optional;", &[])
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            assert!(env.call_method(&loot, "isPresent", "()Z", &[]).unwrap().z().unwrap());

            // 3. Second builder with `noUpdateInterval` + `noLootTable`.
            let b2 = env
                .call_static_method(ENTITY_BUILDER, "createNothing", format!("({MOB_CATEGORY_DESC}){ret_b}"), &[JValue::Object(&misc)])
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            let _ = env.call_method(&b2, "noUpdateInterval", format!("(){ret_b}"), &[]).map_err(|_| crate::java_error(env))?;
            let _ = env.call_method(&b2, "noLootTable", format!("(){ret_b}"), &[]).map_err(|_| crate::java_error(env))?;
            let (marker_id, marker_key) = make_id_and_key(env, &registry_key, "demo:marker")?;
            let built2 = env
                .call_method(&b2, "build", format!("({RESOURCE_KEY_DESC})L{ENTITY_TYPE};"), &[JValue::Object(&marker_key)])
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            let reg2 = env
                .call_static_method(
                    "net/minecraft/core/Registry",
                    "register",
                    "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/Identifier;Ljava/lang/Object;)Ljava/lang/Object;",
                    &[JValue::Object(&registry), JValue::Object(&marker_id), JValue::Object(&built2)],
                )
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            assert!(!env.call_method(&reg2, "hasUpdateInterval", "()Z", &[]).unwrap().z().unwrap());
            assert_eq!(env.call_method(&reg2, "updateInterval", "()I", &[]).unwrap().i().unwrap(), i32::MAX);
            let empty_loot = env
                .call_method(&reg2, "getDefaultLootTable", "()Ljava/util/Optional;", &[])
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            assert!(!env.call_method(&empty_loot, "isPresent", "()Z", &[]).unwrap().z().unwrap());
            with(|s| {
                assert_eq!(s.backend.host().unknown_host_call_count(), 0);
                assert!(s.backend.host().registrations().iter().any(|r| {
                    r.registry == "minecraft:entity_type" && r.id == "demo:golem"
                }));
                assert!(s.backend.host().registrations().iter().any(|r| {
                    r.registry == "minecraft:entity_type" && r.id == "demo:marker"
                }));
            });

            // 4. `counted_numeric_answered` honesty guard taints numeric facets but preserves constants.
            with(|s| s.backend.host().mark_counted_numeric_for_test());
            let b3 = env
                .call_static_method(ENTITY_BUILDER, "createNothing", format!("({MOB_CATEGORY_DESC}){ret_b}"), &[JValue::Object(&misc)])
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            let _ = env.call_method(&b3, "sized", format!("(FF){ret_b}"), &[JValue::Float(1.0), JValue::Float(2.0)]).map_err(|_| crate::java_error(env))?;
            let _ = env.call_method(&b3, "clientTrackingRange", format!("(I){ret_b}"), &[JValue::Int(9)]).map_err(|_| crate::java_error(env))?;
            let _ = env.call_method(&b3, "noUpdateInterval", format!("(){ret_b}"), &[]).map_err(|_| crate::java_error(env))?;
            let _ = env.call_method(&b3, "fireImmune", format!("(){ret_b}"), &[]).map_err(|_| crate::java_error(env))?;
            let (tainted_id, tainted_key) = make_id_and_key(env, &registry_key, "demo:tainted")?;
            let built3 = env
                .call_method(&b3, "build", format!("({RESOURCE_KEY_DESC})L{ENTITY_TYPE};"), &[JValue::Object(&tainted_key)])
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            let reg3 = env
                .call_static_method(
                    "net/minecraft/core/Registry",
                    "register",
                    "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/Identifier;Ljava/lang/Object;)Ljava/lang/Object;",
                    &[JValue::Object(&registry), JValue::Object(&tainted_id), JValue::Object(&built3)],
                )
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            let c0 = with(|s| s.backend.host().unknown_host_call_count());
            assert!(env.call_method(&reg3, "getWidth", "()F", &[]).is_err());
            let _ = crate::java_error(env);
            assert!(env.call_method(&reg3, "clientTrackingRange", "()I", &[]).is_err());
            let _ = crate::java_error(env);
            assert_eq!(with(|s| s.backend.host().unknown_host_call_count()), c0 + 2);
            assert!(!env.call_method(&reg3, "hasUpdateInterval", "()Z", &[]).unwrap().z().unwrap());
            assert!(env.call_method(&reg3, "fireImmune", "()Z", &[]).unwrap().z().unwrap());

            // 5. Mixin honesty guards: targeting `EntityType`, `EntityDimensions`, or `EntityType$Builder` counts!
            let et_name = env.new_string(ENTITY_TYPE).unwrap();
            env.call_static_method("decaf/rt/GameMixins", "markTargeted", "(Ljava/lang/String;)V", &[JValue::Object(&et_name)])
                .map_err(|_| crate::java_error(env))?;
            let c1 = with(|s| s.backend.host().unknown_host_call_count());
            assert!(env.call_method(&registered, "canSummon", "()Z", &[]).is_err());
            let _ = crate::java_error(env);
            assert!(env.call_method(&registered, "getWidth", "()F", &[]).is_err());
            let _ = crate::java_error(env);
            assert!(env.call_method(&registered, "getDefaultLootTable", "()Ljava/util/Optional;", &[]).is_err());
            let _ = crate::java_error(env);
            assert_eq!(with(|s| s.backend.host().unknown_host_call_count()), c1 + 3);

            let dims_name = env.new_string(ENTITY_DIMENSIONS).unwrap();
            env.call_static_method("decaf/rt/GameMixins", "markTargeted", "(Ljava/lang/String;)V", &[JValue::Object(&dims_name)])
                .map_err(|_| crate::java_error(env))?;
            let c2 = with(|s| s.backend.host().unknown_host_call_count());
            assert!(
                env.call_static_method(
                    ENTITY_DIMENSIONS,
                    "scalable",
                    format!("(FF)L{ENTITY_DIMENSIONS};"),
                    &[JValue::Float(1.0), JValue::Float(2.0)],
                )
                .is_err()
            );
            let _ = crate::java_error(env);
            assert_eq!(with(|s| s.backend.host().unknown_host_call_count()), c2 + 1);

            let builder_name = env.new_string(ENTITY_BUILDER).unwrap();
            env.call_static_method("decaf/rt/GameMixins", "markTargeted", "(Ljava/lang/String;)V", &[JValue::Object(&builder_name)])
                .map_err(|_| crate::java_error(env))?;
            let c3 = with(|s| s.backend.host().unknown_host_call_count());
            assert!(
                env.call_static_method(
                    ENTITY_BUILDER,
                    "createNothing",
                    format!("({MOB_CATEGORY_DESC}){ret_b}"),
                    &[JValue::Object(&misc)],
                )
                .is_err()
            );
            let _ = crate::java_error(env);
            assert_eq!(with(|s| s.backend.host().unknown_host_call_count()), c3 + 1);
            Ok(())
        })
        .unwrap();
        attachment.detach().unwrap();
        // SAFETY: session has closed and attachment detached.
        unsafe { vm.destroy() }.unwrap();
        std::fs::remove_dir_all(out).unwrap();
    }
}

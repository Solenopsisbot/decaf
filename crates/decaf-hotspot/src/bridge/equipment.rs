//! JVM-owned 26.3 equipment. The canonical record constructors are straight
//! field stores. Keep reference arguments (including the mutable defense map)
//! in Java. The builder holds the same shared holders as SoundEvents, without
//! resolving their binding or invoking a registry callback on a mod object.
use super::*;
use jni::objects::JValueOwned;

const ARMOR: &str = "net/minecraft/world/item/equipment/ArmorMaterial";
const MATERIALS: &str = "net/minecraft/world/item/equipment/ArmorMaterials";
const ARMOR_TYPE: &str = "net/minecraft/world/item/equipment/ArmorType";
const EQUIP: &str = "net/minecraft/world/item/equipment/Equippable";
const BUILDER: &str = "net/minecraft/world/item/equipment/Equippable$Builder";
const SLOT: &str = "Lnet/minecraft/world/entity/EquipmentSlot;";
const HOLDER: &str = "Lnet/minecraft/core/Holder;";
const KEY: &str = "Lnet/minecraft/resources/ResourceKey;";
const OPTIONAL: &str = "Ljava/util/Optional;";
type Fields = &'static [(&'static str, &'static str)];
const MATERIAL: Fields = &[
    ("durability", "I"),
    ("defense", "Ljava/util/Map;"),
    ("enchantmentValue", "I"),
    ("equipSound", HOLDER),
    ("toughness", "F"),
    ("knockbackResistance", "F"),
    ("repairIngredient", "Lnet/minecraft/tags/TagKey;"),
    ("assetId", KEY),
];
const FIELDS: Fields = &[
    ("slot", SLOT),
    ("equipSound", HOLDER),
    ("assetId", OPTIONAL),
    ("cameraOverlay", OPTIONAL),
    ("allowedEntities", OPTIONAL),
    ("dispensable", "Z"),
    ("swappable", "Z"),
    ("damageOnHurt", "Z"),
    ("equipOnInteract", "Z"),
    ("canBeSheared", "Z"),
    ("shearingSound", HOLDER),
];

/// What `ArmorMaterials.<clinit>` gives the constructor for one constant (javap of 26.3).
struct Material {
    name: &'static str,
    durability: i32,
    /// `makeDefense`'s five numbers, by [`DEFENSE_ORDER`].
    defense: [i32; 5],
    enchantment: i32,
    /// The suffix of its `SoundEvents.ARMOR_EQUIP_*` holder.
    sound: &'static str,
    toughness: f32,
    resistance: f32,
    /// Its `ItemTags` constant.
    repair: &'static str,
}
const DEFENSE_ORDER: [&str; 5] = ["BOOTS", "LEGGINGS", "CHESTPLATE", "HELMET", "BODY"];

#[rustfmt::skip]
const VANILLA: [Material; 9] = {
    const fn row(
        name: &'static str,
        durability: i32,
        defense: [i32; 5],
        enchantment: i32,
        sound: &'static str,
        (toughness, resistance): (f32, f32),
        repair: &'static str,
    ) -> Material {
        Material { name, durability, defense, enchantment, sound, toughness, resistance, repair }
    }
    [
        row("LEATHER", 5, [1, 2, 3, 1, 3], 15, "LEATHER", (0.0, 0.0), "REPAIRS_LEATHER_ARMOR"),
        row("COPPER", 11, [1, 3, 4, 2, 4], 8, "COPPER", (0.0, 0.0), "REPAIRS_COPPER_ARMOR"),
        row("CHAINMAIL", 15, [1, 4, 5, 2, 4], 12, "CHAIN", (0.0, 0.0), "REPAIRS_CHAIN_ARMOR"),
        row("IRON", 15, [2, 5, 6, 2, 5], 9, "IRON", (0.0, 0.0), "REPAIRS_IRON_ARMOR"),
        row("GOLD", 7, [1, 3, 5, 2, 7], 25, "GOLD", (0.0, 0.0), "REPAIRS_GOLD_ARMOR"),
        row("DIAMOND", 33, [3, 6, 8, 3, 11], 10, "DIAMOND", (2.0, 0.0), "REPAIRS_DIAMOND_ARMOR"),
        row("TURTLE_SCUTE", 25, [2, 5, 6, 2, 5], 9, "TURTLE", (0.0, 0.0), "REPAIRS_TURTLE_HELMET"),
        row("NETHERITE", 37, [3, 6, 8, 3, 19], 15, "NETHERITE", (3.0, 0.1), "REPAIRS_NETHERITE_ARMOR"),
        row("ARMADILLO_SCUTE", 4, [3, 6, 8, 3, 11], 10, "WOLF", (0.0, 0.0), "REPAIRS_WOLF_ARMOR"),
    ]
};

/// One `static final` of the game, through its getter: the ordinary static field route.
fn constant<'l>(
    env: &mut JNIEnv<'l>,
    owner: &str,
    name: &str,
    ty: &str,
) -> Result<JObject<'l>, Fail> {
    let getter = format!("$decaf$get${name}");
    Ok(env
        .call_static_method(owner, getter, format!("(){ty}"), &[])?
        .l()?)
}

/// `new ArmorMaterial(..)` as `ArmorMaterials.<clinit>` makes the constant `row`. The record is
/// built by its own constructor route, so it keeps every argument like a mod's.
fn new_material<'l>(env: &mut JNIEnv<'l>, row: &Material) -> Result<JObject<'l>, Fail> {
    // makeDefense 0..42: `Maps.newEnumMap(Map.of(BOOTS, a, LEGGINGS, b, ..))`.
    let entries = env.new_object_array(10, "java/lang/Object", JObject::null())?;
    for (index, (piece, points)) in (0..).zip(DEFENSE_ORDER.iter().zip(row.defense)) {
        let piece = env
            .get_static_field(ARMOR_TYPE, *piece, format!("L{ARMOR_TYPE};"))?
            .l()?;
        let points = boxed_int(env, points)?;
        env.set_object_array_element(&entries, 2 * index, &piece)?;
        env.set_object_array_element(&entries, 2 * index + 1, &points)?;
    }
    let mut operands = Vec::with_capacity(10);
    for index in 0..10 {
        operands.push(env.get_object_array_element(&entries, index)?);
    }
    let operands: Vec<_> = operands.iter().map(JValue::Object).collect();
    let map = env
        .call_static_method(
            "java/util/Map",
            "of",
            format!("({})Ljava/util/Map;", "Ljava/lang/Object;".repeat(10)),
            &operands,
        )?
        .l()?;
    let defense = env
        .call_static_method(
            "com/google/common/collect/Maps",
            "newEnumMap",
            "(Ljava/util/Map;)Ljava/util/EnumMap;",
            &[JValue::Object(&map)],
        )?
        .l()?;
    let sound = format!("ARMOR_EQUIP_{}", row.sound);
    let sound = constant(env, "net/minecraft/sounds/SoundEvents", &sound, HOLDER)?;
    let repair = constant(
        env,
        "net/minecraft/tags/ItemTags",
        row.repair,
        MATERIAL[6].1,
    )?;
    let assets = "net/minecraft/world/item/equipment/EquipmentAssets";
    let asset = constant(env, assets, row.name, KEY)?;
    Ok(env.new_object(
        ARMOR,
        ctor(MATERIAL),
        &[
            JValue::Int(row.durability),
            JValue::Object(&defense),
            JValue::Int(row.enchantment),
            JValue::Object(&sound),
            JValue::Float(row.toughness),
            JValue::Float(row.resistance),
            JValue::Object(&repair),
            JValue::Object(&asset),
        ],
    )?)
}

fn ctor(fields: Fields) -> String {
    let params: String = fields.iter().map(|&(_, ty)| ty).collect();
    format!("({params})V")
}

pub(crate) enum Call<'l> {
    Builder(JObject<'l>),
    Initialize {
        receiver: JObject<'l>,
        id: i64,
        slot: JObject<'l>,
        session: u64,
    },
    Build(Vec<JValueOwned<'l>>),
    /// The first read of the `ArmorMaterials` constant at this index of [`VANILLA`].
    Material(usize),
}

impl<'l> Call<'l> {
    pub(super) fn run(self, env: &mut JNIEnv<'l>) -> Result<JObject<'l>, Fail> {
        match self {
            Self::Builder(slot) => {
                Ok(env.new_object(BUILDER, format!("({SLOT})V"), &[JValue::Object(&slot)])?)
            }
            Self::Build(fields) => {
                let args: Vec<_> = fields.iter().map(JValueOwned::borrow).collect();
                Ok(env.new_object(EQUIP, ctor(FIELDS), &args)?)
            }
            Self::Material(index) => {
                let before = item_values::counted_total(env)?;
                let record = new_material(env, &VANILLA[index])?;
                // A component the host does not know stands for no constant.
                if item_values::counted_total(env)? != before {
                    return Err(Fail::Counted);
                }
                retrying(env, |state, env| {
                    if let Some(first) = state.existing_material(env, index)? {
                        return Ok(first);
                    }
                    let value = state.decode_value(env, &record, &format!("L{ARMOR};"))?;
                    let id = state
                        .handles
                        .id(&value)
                        .filter(|id| state.handles.equipment(*id))
                        .ok_or_else(|| Fail::Refuse("unverified armor material".into()))?;
                    state.pin_for_session(env, id, &record)?;
                    state.vanilla_materials[index] = Some(id);
                    Ok(env.new_local_ref(&record)?)
                })
            }
            Self::Initialize {
                receiver,
                id,
                slot,
                session,
            } => {
                // Equippable.Builder.<init> 4..67, verified by the JDK 25
                // bootstrap. Invoke the ordinary static and registry routes
                // outside the state lock. Run the JDK's own Optional factories.
                let equip = env
                    .call_static_method(
                        "net/minecraft/sounds/SoundEvents",
                        "$decaf$get$ARMOR_EQUIP_GENERIC",
                        format!("(){HOLDER}"),
                        &[],
                    )?
                    .l()?;
                let empty = env
                    .call_static_method(
                        "java/util/Optional",
                        "empty",
                        format!("(){OPTIONAL}"),
                        &[],
                    )?
                    .l()?;
                let registry = env
                    .call_static_method(
                        "net/minecraft/core/registries/BuiltInRegistries",
                        "$decaf$get$SOUND_EVENT",
                        "()Lnet/minecraft/core/Registry;",
                        &[],
                    )?
                    .l()?;
                let shears = env
                    .call_static_method(
                        "net/minecraft/sounds/SoundEvents",
                        "$decaf$get$SHEARS_SNIP",
                        "()Lnet/minecraft/sounds/SoundEvent;",
                        &[],
                    )?
                    .l()?;
                let shear = env
                    .call_method(
                        registry,
                        "wrapAsHolder",
                        format!("(Ljava/lang/Object;){HOLDER}"),
                        &[JValue::Object(&shears)],
                    )?
                    .l()?;
                retrying(env, |state, env| {
                    if state.session_id != session || !state.handles.java_origin(id) {
                        return Err(Fail::Refuse("stale equipment builder".into()));
                    }
                    for holder in [&equip, &shear] {
                        let value = state.decode_value(env, holder, HOLDER)?;
                        if !matches!(&value,Value::Host(h) if h.is_vanilla_sound_holder()) {
                            return Err(Fail::Refuse("unverified equipment sound".into()));
                        }
                    }
                    env.set_field(&receiver, "equipSound", HOLDER, JValue::Object(&equip))?;
                    for field in ["assetId", "cameraOverlay", "allowedEntities"] {
                        env.set_field(&receiver, field, OPTIONAL, JValue::Object(&empty))?;
                    }
                    for field in ["dispensable", "swappable", "damageOnHurt"] {
                        env.set_field(&receiver, field, "Z", JValue::Bool(1))?;
                    }
                    env.set_field(&receiver, "shearingSound", HOLDER, JValue::Object(&shear))?;
                    env.set_field(&receiver, "slot", SLOT, JValue::Object(&slot))?;
                    state.handles.mark_equipment(id, true);
                    Ok(JObject::null())
                })
            }
        }
    }
}

impl State {
    fn existing_material<'l>(
        &self,
        env: &mut JNIEnv<'l>,
        index: usize,
    ) -> Result<Option<JObject<'l>>, Fail> {
        let pin = self.vanilla_materials[index].and_then(|id| self.session_pins.get(&id));
        Ok(match pin {
            Some(pin) => Some(env.new_local_ref(pin.as_obj())?),
            None => None,
        })
    }

    /// The nine `ArmorMaterials` constants, each one real record for the session. `None` while a
    /// selected Mixin may change the fields, the record or `ArmorType`.
    pub(super) fn vanilla_material_answer<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        route: &Route,
        recv: &JObject,
        args: Option<&JObjectArray>,
    ) -> Result<Option<Produced<'l>>, Fail> {
        let r = &route.member;
        if route.kind != RouteKind::StaticField || r.owner != MATERIALS {
            return Ok(None);
        }
        let Some(index) = VANILLA.iter().position(|row| row.name == r.name) else {
            return Ok(None);
        };
        if r.descriptor != format!("L{ARMOR};")
            || !self.facts.pinned_fabric_surface()
            || !self.routes.uses_facts(&self.facts)
            || !self
                .routes
                .fact_static_field(MATERIALS, &r.name, &r.descriptor)
            || !env
                .call_static_method("decaf/rt/Carriers", "isEquipmentSurface", "()Z", &[])?
                .z()?
            || !self.selected_mixins_leave(MATERIALS, &r.name, &r.descriptor, &[ARMOR, ARMOR_TYPE])
            || !self.backend.host().game_method_exact(
                MATERIALS,
                "makeDefense",
                "(IIIII)Ljava/util/Map;",
            )
        {
            return Ok(None);
        }
        if !recv.is_null() || args.is_some_and(|a| !a.is_null()) {
            return Err(Fail::Refuse("malformed ArmorMaterials field read".into()));
        }
        self.backend.host_calls += 1;
        if let Some(record) = self.existing_material(env, index)? {
            return Ok(Some(Produced::GlobalObject(record)));
        }
        Ok(Some(Produced::Equipment(Call::Material(index))))
    }

    fn equipment_operand<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        args: &JObjectArray,
        index: i32,
        ty: &str,
    ) -> Result<JValueOwned<'l>, Fail> {
        let arg = env.get_object_array_element(args, index)?;
        let class = match ty {
            "I" => "java/lang/Integer",
            "F" => "java/lang/Float",
            "Z" => "java/lang/Boolean",
            _ => &ty[1..ty.len() - 1],
        };
        if arg.is_null() && ty.starts_with('L') {
            return Ok(JValueOwned::Object(arg));
        }
        if arg.is_null() || !self.is_instance_of(env, &arg, class)? {
            return Err(Fail::Refuse("invalid equipment argument".into()));
        }
        match ty {
            "I" => Ok(env.call_method(arg, "intValue", "()I", &[])?),
            "F" => Ok(env.call_method(arg, "floatValue", "()F", &[])?),
            "Z" => Ok(env.call_method(arg, "booleanValue", "()Z", &[])?),
            _ => {
                let value = self.decode_value(env, &arg, ty)?;
                Door::Host.refuse_placeholder_arguments(&[value])?;
                Ok(JValueOwned::Object(arg))
            }
        }
    }

    /// Whether `setDamageOnHurt`'s argument is the mod's own: Mixin's selection is complete, so
    /// `mixin_targeted` has seen every config, and either no counted call has answered a number or
    /// a boolean yet, or the caller's code gives a constant (`decaf.rt.EquipmentLiterals`).
    fn damage_on_hurt_known(&mut self, env: &mut JNIEnv, raw: &JObjectArray) -> Result<bool, Fail> {
        if !block_entities::selection_complete(env) {
            return Ok(false);
        }
        if !self.backend.host().is_counted_numeric_answered() {
            return Ok(true);
        }
        Ok(env
            .call_static_method(
                "decaf/rt/EquipmentLiterals",
                "verified",
                "([Ljava/lang/Object;)Z",
                &[JValue::Object(raw)],
            )?
            .z()?)
    }

    pub(super) fn equipment_answer<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        route: &Route,
        receiver: Option<&Value>,
        recv: &JObject,
        args: Option<&JObjectArray>,
    ) -> Result<Option<Produced<'l>>, Fail> {
        let r = &route.member;
        let owner = r.owner.as_str();
        if !matches!(owner, ARMOR | EQUIP | BUILDER)
            || !self.facts.pinned_fabric_surface()
            || !self.routes.uses_facts(&self.facts)
            || !env
                .call_static_method("decaf/rt/Carriers", "isEquipmentSurface", "()Z", &[])?
                .z()?
        {
            return Ok(None);
        }
        // With a selected Mixin on either class its 26.3 body may not be the one that runs. The
        // builder stands for both: `build` answers the record's constructor.
        if owner != ARMOR && self.mixin_targeted(env, &[EQUIP, BUILDER])? {
            if let Some(id) = receiver.and_then(|value| self.handles.id(value)) {
                self.handles.mark_equipment(id, false);
            }
            return Ok(None);
        }
        let args = args.filter(|a| !a.is_null());
        let arity = args.map_or(Ok(0), |a| env.get_array_length(a))? as usize;
        if route.kind == RouteKind::Static
            && recv.is_null()
            && owner == EQUIP
            && r.name == "builder"
            && r.descriptor == format!("({SLOT})L{BUILDER};")
            && arity == 1
        {
            let slot = self.equipment_operand(env, args.unwrap(), 0, SLOT)?.l()?;
            self.backend.host_calls += 1;
            return Ok(Some(Produced::Equipment(Call::Builder(slot))));
        }
        let Some(receiver) = receiver else {
            return Ok(None);
        };
        if route.kind != RouteKind::Virtual
            || !java_allocated(receiver)
            || !self.is_instance_of(env, recv, owner)?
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
        let fields = if owner == ARMOR { MATERIAL } else { FIELDS };
        let answer = if route.is_constructor && !self.handles.equipment(id) {
            if owner == BUILDER && r.descriptor == format!("({SLOT})V") && arity == 1 {
                let slot = self.equipment_operand(env, args.unwrap(), 0, SLOT)?.l()?;
                Produced::Equipment(Call::Initialize {
                    receiver: env.new_local_ref(recv)?,
                    id,
                    slot,
                    session: self.session_id,
                })
            } else if owner != BUILDER && r.descriptor == ctor(fields) && arity == fields.len() {
                let mut values = Vec::new();
                for (i, &(_, ty)) in fields.iter().enumerate() {
                    values.push(self.equipment_operand(env, args.unwrap(), i as i32, ty)?);
                }
                for (&(field, ty), value) in fields.iter().zip(&values) {
                    env.set_field(recv, field, ty, value.borrow())?;
                }
                self.handles.mark_equipment(id, true);
                Produced::Value(Value::Void, Arc::clone(&route.result))
            } else {
                return Ok(None);
            }
        } else if !self.handles.equipment(id) {
            return Ok(None);
        } else if owner == BUILDER {
            if r.name == "build" && r.descriptor == format!("()L{EQUIP};") && arity == 0 {
                let values = FIELDS
                    .iter()
                    .map(|&(name, ty)| env.get_field(recv, name, ty))
                    .collect::<Result<Vec<_>, _>>()?;
                Produced::Equipment(Call::Build(values))
            } else if r.name == "setEquipSound"
                && r.descriptor == format!("({HOLDER})L{BUILDER};")
                && arity == 1
            {
                let sound = self.equipment_operand(env, args.unwrap(), 0, HOLDER)?;
                env.set_field(recv, "equipSound", HOLDER, sound.borrow())?;
                Produced::GlobalObject(env.new_local_ref(recv)?)
            } else if r.name == "setAsset"
                && r.descriptor == format!("({KEY})L{BUILDER};")
                && arity == 1
            {
                let asset = self.equipment_operand(env, args.unwrap(), 0, KEY)?;
                let wrapped = env.call_static_method(
                    "java/util/Optional",
                    "of",
                    format!("(Ljava/lang/Object;){OPTIONAL}"),
                    &[asset.borrow()],
                )?;
                env.set_field(recv, "assetId", OPTIONAL, wrapped.borrow())?;
                Produced::GlobalObject(env.new_local_ref(recv)?)
            } else if r.name == "setDamageOnHurt"
                && r.descriptor == format!("(Z)L{BUILDER};")
                && arity == 1
                && self.damage_on_hurt_known(env, args.unwrap())?
            {
                let hurt = self.equipment_operand(env, args.unwrap(), 0, "Z")?;
                env.set_field(recv, "damageOnHurt", "Z", hurt.borrow())?;
                Produced::GlobalObject(env.new_local_ref(recv)?)
            } else {
                // A counted mutation cannot leave a clean snapshot behind.
                self.handles.mark_equipment(id, false);
                return Ok(None);
            }
        } else if arity == 0
            && let Some(&(field, ty)) = fields
                .iter()
                .find(|&&(name, ty)| name == r.name && r.descriptor == format!("(){ty}"))
        {
            let v = env.get_field(recv, field, ty)?;
            if ty.starts_with('L') {
                Produced::GlobalObject(v.l()?)
            } else {
                let value = match ty {
                    "I" => Value::Int(v.i()?),
                    "Z" => Value::Int(i32::from(v.z()?)),
                    "F" => Value::Float(f64::from(v.f()?)),
                    _ => return Ok(None),
                };
                Produced::Value(value, Arc::clone(&route.result))
            }
        } else {
            return Ok(None);
        };
        self.backend.host_calls += 1;
        Ok(Some(answer))
    }
}

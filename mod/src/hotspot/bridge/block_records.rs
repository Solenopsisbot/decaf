//! Static record graph captured in a JDK 25 run of vanilla 26.3 after bootstrap.
//! Each edge names a public static final field found by **identity**, including
//! WoodType.setType. The names are interned string constants. Only the five
//! canonical constructors (plain field stores in javap) may restore components.
//! No registry enumeration or codec is inferred. A mod's own set and wood types, and their
//! registration, are `wood_builders.rs`.
use super::*;

const BLOCKS: &str = "net/minecraft/world/level/block/Blocks";
const COLLECTION: &str = "net/minecraft/world/level/block/WeatheringCopperCollection";
const GROUP: &str = "net/minecraft/world/level/block/WeatheringCopperCollection$ByState";
const OBJECT: &str = "java/lang/Object";
const GROUP_FIELDS: Fields = &[
    ("unaffected", OBJECT),
    ("exposed", OBJECT),
    ("weathered", OBJECT),
    ("oxidized", OBJECT),
];
const PAIR: Fields = &[("weathering", GROUP), ("waxed", GROUP)];
pub(super) const SET: &str = "net/minecraft/world/level/block/state/properties/BlockSetType";
pub(super) const WOOD: &str = "net/minecraft/world/level/block/state/properties/WoodType";
pub(super) const PRESSURE: &str =
    "net/minecraft/world/level/block/state/properties/BlockSetType$PressurePlateSensitivity";
pub(super) const EVENT: &str = "net/minecraft/sounds/SoundEvent";
pub(super) const SOUND: &str = "net/minecraft/world/level/block/SoundType";
const STRING: &str = "java/lang/String";
const TABLE: &str = "BlockSetType	IRON	iron	false	false	false	EVERYTHING	IRON	IRON_DOOR_CLOSE	IRON_DOOR_OPEN	IRON_TRAPDOOR_CLOSE	IRON_TRAPDOOR_OPEN	METAL_PRESSURE_PLATE_CLICK_OFF	METAL_PRESSURE_PLATE_CLICK_ON	STONE_BUTTON_CLICK_OFF	STONE_BUTTON_CLICK_ON
BlockSetType	COPPER	copper	true	true	false	EVERYTHING	COPPER	COPPER_DOOR_CLOSE	COPPER_DOOR_OPEN	COPPER_TRAPDOOR_CLOSE	COPPER_TRAPDOOR_OPEN	METAL_PRESSURE_PLATE_CLICK_OFF	METAL_PRESSURE_PLATE_CLICK_ON	STONE_BUTTON_CLICK_OFF	STONE_BUTTON_CLICK_ON
BlockSetType	GOLD	gold	false	true	false	EVERYTHING	METAL	IRON_DOOR_CLOSE	IRON_DOOR_OPEN	IRON_TRAPDOOR_CLOSE	IRON_TRAPDOOR_OPEN	METAL_PRESSURE_PLATE_CLICK_OFF	METAL_PRESSURE_PLATE_CLICK_ON	STONE_BUTTON_CLICK_OFF	STONE_BUTTON_CLICK_ON
BlockSetType	STONE	stone	true	true	false	MOBS	STONE	IRON_DOOR_CLOSE	IRON_DOOR_OPEN	IRON_TRAPDOOR_CLOSE	IRON_TRAPDOOR_OPEN	STONE_PRESSURE_PLATE_CLICK_OFF	STONE_PRESSURE_PLATE_CLICK_ON	STONE_BUTTON_CLICK_OFF	STONE_BUTTON_CLICK_ON
BlockSetType	POLISHED_BLACKSTONE	polished_blackstone	true	true	false	MOBS	STONE	IRON_DOOR_CLOSE	IRON_DOOR_OPEN	IRON_TRAPDOOR_CLOSE	IRON_TRAPDOOR_OPEN	STONE_PRESSURE_PLATE_CLICK_OFF	STONE_PRESSURE_PLATE_CLICK_ON	STONE_BUTTON_CLICK_OFF	STONE_BUTTON_CLICK_ON
BlockSetType	OAK	oak	true	true	true	EVERYTHING	WOOD	WOODEN_DOOR_CLOSE	WOODEN_DOOR_OPEN	WOODEN_TRAPDOOR_CLOSE	WOODEN_TRAPDOOR_OPEN	WOODEN_PRESSURE_PLATE_CLICK_OFF	WOODEN_PRESSURE_PLATE_CLICK_ON	WOODEN_BUTTON_CLICK_OFF	WOODEN_BUTTON_CLICK_ON
BlockSetType	SPRUCE	spruce	true	true	true	EVERYTHING	WOOD	WOODEN_DOOR_CLOSE	WOODEN_DOOR_OPEN	WOODEN_TRAPDOOR_CLOSE	WOODEN_TRAPDOOR_OPEN	WOODEN_PRESSURE_PLATE_CLICK_OFF	WOODEN_PRESSURE_PLATE_CLICK_ON	WOODEN_BUTTON_CLICK_OFF	WOODEN_BUTTON_CLICK_ON
BlockSetType	BIRCH	birch	true	true	true	EVERYTHING	WOOD	WOODEN_DOOR_CLOSE	WOODEN_DOOR_OPEN	WOODEN_TRAPDOOR_CLOSE	WOODEN_TRAPDOOR_OPEN	WOODEN_PRESSURE_PLATE_CLICK_OFF	WOODEN_PRESSURE_PLATE_CLICK_ON	WOODEN_BUTTON_CLICK_OFF	WOODEN_BUTTON_CLICK_ON
BlockSetType	ACACIA	acacia	true	true	true	EVERYTHING	WOOD	WOODEN_DOOR_CLOSE	WOODEN_DOOR_OPEN	WOODEN_TRAPDOOR_CLOSE	WOODEN_TRAPDOOR_OPEN	WOODEN_PRESSURE_PLATE_CLICK_OFF	WOODEN_PRESSURE_PLATE_CLICK_ON	WOODEN_BUTTON_CLICK_OFF	WOODEN_BUTTON_CLICK_ON
BlockSetType	CHERRY	cherry	true	true	true	EVERYTHING	CHERRY_WOOD	CHERRY_WOOD_DOOR_CLOSE	CHERRY_WOOD_DOOR_OPEN	CHERRY_WOOD_TRAPDOOR_CLOSE	CHERRY_WOOD_TRAPDOOR_OPEN	CHERRY_WOOD_PRESSURE_PLATE_CLICK_OFF	CHERRY_WOOD_PRESSURE_PLATE_CLICK_ON	CHERRY_WOOD_BUTTON_CLICK_OFF	CHERRY_WOOD_BUTTON_CLICK_ON
BlockSetType	JUNGLE	jungle	true	true	true	EVERYTHING	WOOD	WOODEN_DOOR_CLOSE	WOODEN_DOOR_OPEN	WOODEN_TRAPDOOR_CLOSE	WOODEN_TRAPDOOR_OPEN	WOODEN_PRESSURE_PLATE_CLICK_OFF	WOODEN_PRESSURE_PLATE_CLICK_ON	WOODEN_BUTTON_CLICK_OFF	WOODEN_BUTTON_CLICK_ON
BlockSetType	DARK_OAK	dark_oak	true	true	true	EVERYTHING	WOOD	WOODEN_DOOR_CLOSE	WOODEN_DOOR_OPEN	WOODEN_TRAPDOOR_CLOSE	WOODEN_TRAPDOOR_OPEN	WOODEN_PRESSURE_PLATE_CLICK_OFF	WOODEN_PRESSURE_PLATE_CLICK_ON	WOODEN_BUTTON_CLICK_OFF	WOODEN_BUTTON_CLICK_ON
BlockSetType	PALE_OAK	pale_oak	true	true	true	EVERYTHING	WOOD	WOODEN_DOOR_CLOSE	WOODEN_DOOR_OPEN	WOODEN_TRAPDOOR_CLOSE	WOODEN_TRAPDOOR_OPEN	WOODEN_PRESSURE_PLATE_CLICK_OFF	WOODEN_PRESSURE_PLATE_CLICK_ON	WOODEN_BUTTON_CLICK_OFF	WOODEN_BUTTON_CLICK_ON
BlockSetType	POPLAR	poplar	true	true	true	EVERYTHING	WOOD	WOODEN_DOOR_CLOSE	WOODEN_DOOR_OPEN	WOODEN_TRAPDOOR_CLOSE	WOODEN_TRAPDOOR_OPEN	WOODEN_PRESSURE_PLATE_CLICK_OFF	WOODEN_PRESSURE_PLATE_CLICK_ON	WOODEN_BUTTON_CLICK_OFF	WOODEN_BUTTON_CLICK_ON
BlockSetType	CRIMSON	crimson	true	true	true	EVERYTHING	NETHER_WOOD	NETHER_WOOD_DOOR_CLOSE	NETHER_WOOD_DOOR_OPEN	NETHER_WOOD_TRAPDOOR_CLOSE	NETHER_WOOD_TRAPDOOR_OPEN	NETHER_WOOD_PRESSURE_PLATE_CLICK_OFF	NETHER_WOOD_PRESSURE_PLATE_CLICK_ON	NETHER_WOOD_BUTTON_CLICK_OFF	NETHER_WOOD_BUTTON_CLICK_ON
BlockSetType	WARPED	warped	true	true	true	EVERYTHING	NETHER_WOOD	NETHER_WOOD_DOOR_CLOSE	NETHER_WOOD_DOOR_OPEN	NETHER_WOOD_TRAPDOOR_CLOSE	NETHER_WOOD_TRAPDOOR_OPEN	NETHER_WOOD_PRESSURE_PLATE_CLICK_OFF	NETHER_WOOD_PRESSURE_PLATE_CLICK_ON	NETHER_WOOD_BUTTON_CLICK_OFF	NETHER_WOOD_BUTTON_CLICK_ON
BlockSetType	MANGROVE	mangrove	true	true	true	EVERYTHING	WOOD	WOODEN_DOOR_CLOSE	WOODEN_DOOR_OPEN	WOODEN_TRAPDOOR_CLOSE	WOODEN_TRAPDOOR_OPEN	WOODEN_PRESSURE_PLATE_CLICK_OFF	WOODEN_PRESSURE_PLATE_CLICK_ON	WOODEN_BUTTON_CLICK_OFF	WOODEN_BUTTON_CLICK_ON
BlockSetType	BAMBOO	bamboo	true	true	true	EVERYTHING	BAMBOO_WOOD	BAMBOO_WOOD_DOOR_CLOSE	BAMBOO_WOOD_DOOR_OPEN	BAMBOO_WOOD_TRAPDOOR_CLOSE	BAMBOO_WOOD_TRAPDOOR_OPEN	BAMBOO_WOOD_PRESSURE_PLATE_CLICK_OFF	BAMBOO_WOOD_PRESSURE_PLATE_CLICK_ON	BAMBOO_WOOD_BUTTON_CLICK_OFF	BAMBOO_WOOD_BUTTON_CLICK_ON
WoodType	OAK	oak	OAK	WOOD	HANGING_SIGN	FENCE_GATE_CLOSE	FENCE_GATE_OPEN
WoodType	SPRUCE	spruce	SPRUCE	WOOD	HANGING_SIGN	FENCE_GATE_CLOSE	FENCE_GATE_OPEN
WoodType	BIRCH	birch	BIRCH	WOOD	HANGING_SIGN	FENCE_GATE_CLOSE	FENCE_GATE_OPEN
WoodType	ACACIA	acacia	ACACIA	WOOD	HANGING_SIGN	FENCE_GATE_CLOSE	FENCE_GATE_OPEN
WoodType	CHERRY	cherry	CHERRY	CHERRY_WOOD	CHERRY_WOOD_HANGING_SIGN	CHERRY_WOOD_FENCE_GATE_CLOSE	CHERRY_WOOD_FENCE_GATE_OPEN
WoodType	JUNGLE	jungle	JUNGLE	WOOD	HANGING_SIGN	FENCE_GATE_CLOSE	FENCE_GATE_OPEN
WoodType	DARK_OAK	dark_oak	DARK_OAK	WOOD	HANGING_SIGN	FENCE_GATE_CLOSE	FENCE_GATE_OPEN
WoodType	PALE_OAK	pale_oak	PALE_OAK	WOOD	HANGING_SIGN	FENCE_GATE_CLOSE	FENCE_GATE_OPEN
WoodType	POPLAR	poplar	POPLAR	WOOD	HANGING_SIGN	FENCE_GATE_CLOSE	FENCE_GATE_OPEN
WoodType	CRIMSON	crimson	CRIMSON	NETHER_WOOD	NETHER_WOOD_HANGING_SIGN	NETHER_WOOD_FENCE_GATE_CLOSE	NETHER_WOOD_FENCE_GATE_OPEN
WoodType	WARPED	warped	WARPED	NETHER_WOOD	NETHER_WOOD_HANGING_SIGN	NETHER_WOOD_FENCE_GATE_CLOSE	NETHER_WOOD_FENCE_GATE_OPEN
WoodType	MANGROVE	mangrove	MANGROVE	WOOD	HANGING_SIGN	FENCE_GATE_CLOSE	FENCE_GATE_OPEN
WoodType	BAMBOO	bamboo	BAMBOO	BAMBOO_WOOD	BAMBOO_WOOD_HANGING_SIGN	BAMBOO_WOOD_FENCE_GATE_CLOSE	BAMBOO_WOOD_FENCE_GATE_OPEN
";
pub(super) type Fields = &'static [(&'static str, &'static str)];
pub(super) const SET_FIELDS: Fields = &[
    ("name", STRING),
    ("canOpenByHand", "Z"),
    ("canOpenByWindCharge", "Z"),
    ("canButtonBeActivatedByArrows", "Z"),
    ("pressurePlateSensitivity", PRESSURE),
    ("soundType", SOUND),
    ("doorClose", EVENT),
    ("doorOpen", EVENT),
    ("trapdoorClose", EVENT),
    ("trapdoorOpen", EVENT),
    ("pressurePlateClickOff", EVENT),
    ("pressurePlateClickOn", EVENT),
    ("buttonClickOff", EVENT),
    ("buttonClickOn", EVENT),
];
// w1220-p1: 26.3 `BlockItemTagId` (javap: canonical constructor `block`, `item` plain stores;
// accessors plain getfield). `BlockItemTags.<NAME>` is `BlockItemTagId.create(...)` of two
// interned `TagKey`s (offline capture), so a restored record holds the host's pinned keys.
const TAG_ID: &str = "net/minecraft/tags/BlockItemTagId";
const TAG_IDS: &str = "net/minecraft/tags/BlockItemTags";
const TAG_KEY: &str = "net/minecraft/tags/TagKey";
const TAG_FIELDS: Fields = &[("block", TAG_KEY), ("item", TAG_KEY)];
pub(super) const WOOD_FIELDS: Fields = &[
    ("name", STRING),
    ("setType", SET),
    ("soundType", SOUND),
    ("hangingSignSoundType", SOUND),
    ("fenceGateClose", EVENT),
    ("fenceGateOpen", EVENT),
];

pub(super) fn descriptor(ty: &str) -> String {
    if ty == "Z" {
        ty.into()
    } else {
        format!("L{ty};")
    }
}

pub(super) fn constructor(fields: Fields) -> String {
    let params: String = fields.iter().map(|(_, ty)| descriptor(ty)).collect();
    format!("({params})V")
}

pub(crate) struct Wood {
    owner: &'static str,
    name: &'static str,
    fields: Fields,
    values: Vec<&'static str>,
    session: u64,
}

impl Wood {
    pub(super) fn run<'l>(self, env: &mut JNIEnv<'l>) -> Result<JObject<'l>, Fail> {
        // No state borrow across an initializer, a generated static getter or
        // the canonical constructor. Each component uses its normal JVM route.
        env.ensure_local_capacity(48)?;
        let mut objects = Vec::new();
        for (&(_, ty), &value) in self.fields.iter().zip(&self.values) {
            let obj = match ty {
                STRING => env
                    .call_method(
                        env.new_string(value)?,
                        "intern",
                        "()Ljava/lang/String;",
                        &[],
                    )?
                    .l()?,
                PRESSURE => env.get_static_field(ty, value, descriptor(ty))?.l()?,
                "Z" => JObject::null(),
                _ => {
                    let class = if ty == EVENT {
                        "net/minecraft/sounds/SoundEvents"
                    } else {
                        ty
                    };
                    env.call_static_method(
                        class,
                        format!("$decaf$get${value}"),
                        format!("()L{ty};"),
                        &[],
                    )?
                    .l()?
                }
            };
            objects.push(obj);
        }
        let args: Vec<_> = objects
            .iter()
            .zip(&self.values)
            .zip(self.fields)
            .map(|((obj, &value), &(_, ty))| {
                if ty == "Z" {
                    JValue::Bool(u8::from(value == "true"))
                } else {
                    JValue::Object(obj)
                }
            })
            .collect();
        let record = env.new_object(self.owner, constructor(self.fields), &args)?;
        retrying(env, |state, env| {
            if state.session_id != self.session {
                return Err(Fail::Refuse("wood record changed session".into()));
            }
            let key = (self.owner, self.name);
            if let Some(id) = state.block_record_roots.get(&key) {
                return Ok(env.new_local_ref(state.session_pins[id].as_obj())?);
            }
            let object = state.decode_value(env, &record, "Ljava/lang/Object;")?;
            let id = state
                .handles
                .id(&object)
                .filter(|_| java_allocated(&object))
                .ok_or_else(|| Fail::Refuse("unlinked wood record".into()))?;
            state.pin_for_session(env, id, &record)?;
            state.block_record_roots.insert(key, id);
            Ok(env.new_local_ref(&record)?)
        })
    }
}

pub(crate) enum Read {
    Wood(Wood),
    Copper {
        blocks: Vec<Value>,
        session: u64,
    },
    /// `BlockItemTags.<name>`: its two interned keys in component order.
    TagId {
        name: &'static str,
        keys: [Value; 2],
        session: u64,
    },
}

/// Restore one `BlockItemTags` record: encode the two pinned keys, run the canonical
/// constructor (whose route stores them, below) and pin the record as the field's only value.
fn tag_id<'l>(
    env: &mut JNIEnv<'l>,
    name: &'static str,
    keys: [Value; 2],
    session: u64,
) -> Result<JObject<'l>, Fail> {
    let mut components = Vec::with_capacity(2);
    for key in keys {
        components.push(retrying(env, |state, env| {
            if state.session_id != session {
                return Err(Fail::Refuse("tag record changed session".into()));
            }
            let object = state.encode_value(env, key.clone(), &descriptor(TAG_KEY))?;
            if !state.is_instance_of(env, &object, TAG_KEY)? {
                return Err(Fail::Refuse("wrong tag record component class".into()));
            }
            Ok(object)
        })?);
    }
    let args: Vec<_> = components.iter().map(JValue::Object).collect();
    let record = env.new_object(TAG_ID, constructor(TAG_FIELDS), &args)?;
    retrying(env, |state, env| {
        if state.session_id != session {
            return Err(Fail::Refuse("tag record changed session".into()));
        }
        let key = (TAG_IDS, name);
        if let Some(id) = state.block_record_roots.get(&key) {
            return Ok(env.new_local_ref(state.session_pins[id].as_obj())?);
        }
        let object = state.decode_value(env, &record, "Ljava/lang/Object;")?;
        let id = state
            .handles
            .id(&object)
            .filter(|_| java_allocated(&object))
            .ok_or_else(|| Fail::Refuse("unlinked tag record".into()))?;
        state.pin_for_session(env, id, &record)?;
        state.block_record_roots.insert(key, id);
        Ok(env.new_local_ref(&record)?)
    })
}

impl Read {
    pub(super) fn run<'l>(self, env: &mut JNIEnv<'l>) -> Result<JObject<'l>, Fail> {
        let (blocks, session) = match self {
            Self::Wood(wood) => return wood.run(env),
            Self::TagId {
                name,
                keys,
                session,
            } => return tag_id(env, name, keys, session),
            Self::Copper { blocks, session } => (blocks, session),
        };
        let mut groups = Vec::new();
        let (stages, tail) = blocks.as_chunks::<4>();
        if stages.len() != 2 || !tail.is_empty() {
            return Err(Fail::Refuse("incomplete copper collection".into()));
        }
        for group in stages {
            let mut components = Vec::new();
            for block in group {
                let Value::Host(h) = block else {
                    return Err(Fail::Refuse("unverified copper component".into()));
                };
                let class = h
                    .copper_chest_class()
                    .ok_or_else(|| Fail::Refuse("unknown copper block".into()))?;
                components.push(retrying(env, |state, env| {
                    if state.session_id != session {
                        return Err(Fail::Refuse("copper record changed session".into()));
                    }
                    let object = state.encode_value(env, block.clone(), &descriptor(class))?;
                    if !state.is_instance_of(env, &object, class)? {
                        return Err(Fail::Refuse("wrong copper component class".into()));
                    }
                    Ok(object)
                })?);
            }
            let args: Vec<_> = components.iter().map(JValue::Object).collect();
            groups.push(env.new_object(GROUP, constructor(GROUP_FIELDS), &args)?);
        }
        let args: Vec<_> = groups.iter().map(JValue::Object).collect();
        let record = env.new_object(COLLECTION, constructor(PAIR), &args)?;
        retrying(env, |state, env| {
            if state.session_id != session {
                return Err(Fail::Refuse("copper record changed session".into()));
            }
            let key = (BLOCKS, "COPPER_CHEST");
            if let Some(id) = state.block_record_roots.get(&key) {
                return Ok(env.new_local_ref(state.session_pins[id].as_obj())?);
            }
            let mut ids = Vec::new();
            for obj in groups.iter().chain([&record]) {
                let value = state.decode_value(env, obj, "Ljava/lang/Object;")?;
                let id = state
                    .handles
                    .id(&value)
                    .filter(|_| java_allocated(&value))
                    .ok_or_else(|| Fail::Refuse("unlinked copper record".into()))?;
                ids.push(id);
            }
            state.pin_for_session(env, ids[2], &record)?;
            // The outer record owns both ByState records. Keep their
            // generation numbers for accessor checks, no extra global pins.
            for ((name, _), id) in PAIR.iter().zip(&ids) {
                state.block_record_roots.insert((COLLECTION, name), *id);
            }
            state.block_record_roots.insert(key, ids[2]);
            Ok(env.new_local_ref(&record)?)
        })
    }
}

impl State {
    /// The `BlockSetType` constant `value` is, by its identity: a mod's own set type is none,
    /// whatever its components say.
    pub(super) fn block_set_type(&self, value: &Value) -> Option<&'static str> {
        let id = self.handles.id(value)?;
        self.block_record_roots
            .iter()
            .find(|((owner, _), root)| *owner == SET && **root == id)
            .map(|((_, name), _)| *name)
    }

    pub(super) fn block_record_answer<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        route: &Route,
        receiver: Option<&Value>,
        recv: &JObject,
        args: Option<&JObjectArray>,
    ) -> Result<Option<Produced<'l>>, Fail> {
        let r = &route.member;
        let (owner, fields) = match r.owner.as_str() {
            BLOCKS if r.name == "COPPER_CHEST" => (BLOCKS, PAIR),
            COLLECTION => (COLLECTION, PAIR),
            GROUP => (GROUP, GROUP_FIELDS),
            SET => (SET, SET_FIELDS),
            WOOD => (WOOD, WOOD_FIELDS),
            TAG_ID => (TAG_ID, TAG_FIELDS),
            TAG_IDS => (TAG_IDS, TAG_FIELDS),
            _ => return Ok(None),
        };
        // w1220-p1b (review P2-1): a captured static, or a record of a captured class, answers
        // only while the launch's selected game Mixins leave it as vanilla builds it
        // (`game_mixin_gate`); otherwise the call takes the ordinary counted path.
        let exact = if route.kind == RouteKind::StaticField {
            let values: &[&str] = match owner {
                BLOCKS => &[COLLECTION, GROUP],
                SET | WOOD => &[PRESSURE],
                TAG_IDS => &[TAG_ID],
                _ => &[],
            };
            self.selected_mixins_leave(owner, &r.name, &r.descriptor, values)
        } else {
            self.backend.host().game_class_exact(owner)
        };
        if !exact {
            return Ok(None);
        }
        if !self.facts.pinned_fabric_surface()
            || !self.routes.uses_facts(&self.facts)
            || !env
                .call_static_method(
                    "decaf/rt/Carriers",
                    match owner {
                        SET | WOOD => "isWoodSurface",
                        TAG_ID | TAG_IDS => "isBlockItemTagSurface",
                        _ => "isCopperSurface",
                    },
                    "()Z",
                    &[],
                )?
                .z()?
        {
            return Ok(None);
        }
        let arity = args
            .filter(|v| !v.is_null())
            .map_or(Ok(0), |a| env.get_array_length(a))?;
        if owner == BLOCKS
            && route.kind == RouteKind::StaticField
            && recv.is_null()
            && arity == 0
            && r.descriptor == descriptor(COLLECTION)
            && self.routes.fact_static_field(owner, &r.name, &r.descriptor)
        {
            if let Some(id) = self.block_record_roots.get(&(BLOCKS, "COPPER_CHEST")) {
                self.backend.host_calls += 1;
                return Ok(Some(Produced::GlobalObject(
                    env.new_local_ref(self.session_pins[id].as_obj())?,
                )));
            }
            let Some(blocks) = self.backend.host().copper_chest_components() else {
                return Ok(None);
            };
            self.backend.host_calls += 1;
            return Ok(Some(Produced::BlockRecord(Read::Copper {
                blocks,
                session: self.session_id,
            })));
        }
        if route.kind == RouteKind::StaticField
            && owner == TAG_IDS
            && recv.is_null()
            && arity == 0
            && r.descriptor == descriptor(TAG_ID)
            && self.routes.fact_static_field(owner, &r.name, &r.descriptor)
            && let Some((name, block, item)) = self.backend.host().block_item_tag(&r.name)
        {
            self.backend.host_calls += 1;
            if let Some(id) = self.block_record_roots.get(&(owner, name)) {
                return Ok(Some(Produced::GlobalObject(
                    env.new_local_ref(self.session_pins[id].as_obj())?,
                )));
            }
            return Ok(Some(Produced::BlockRecord(Read::TagId {
                name,
                keys: [block, item],
                session: self.session_id,
            })));
        }
        if route.kind == RouteKind::StaticField
            && matches!(owner, SET | WOOD)
            && recv.is_null()
            && arity == 0
            && r.descriptor == descriptor(owner)
        {
            let class = owner.rsplit('/').next().unwrap();
            let Some((name, values)) = TABLE.lines().find_map(|line| {
                let mut row = line.split('\t');
                let kind = row.next()?;
                let name = row.next()?;
                (kind == class && name == r.name).then(|| (name, row.collect::<Vec<_>>()))
            }) else {
                return Ok(None);
            };
            if fields.len() != values.len()
                || !self.routes.fact_static_field(owner, name, &r.descriptor)
            {
                return Ok(None);
            }
            self.backend.host_calls += 1;
            if let Some(id) = self.block_record_roots.get(&(owner, name)) {
                return Ok(Some(Produced::GlobalObject(
                    env.new_local_ref(self.session_pins[id].as_obj())?,
                )));
            }
            return Ok(Some(Produced::BlockRecord(Read::Wood(Wood {
                owner,
                name,
                fields,
                values,
                session: self.session_id,
            }))));
        }
        let Some(object) = receiver else {
            return Ok(None);
        };
        if matches!(owner, BLOCKS | TAG_IDS)
            || route.kind != RouteKind::Virtual
            || !java_allocated(object)
            || !self.is_instance_of(env, recv, owner)?
        {
            return Ok(None);
        }
        if route.is_constructor
            && r.descriptor == constructor(fields)
            && arity as usize == fields.len()
        {
            let args = transfer::arguments(env, args, fields.len())?;
            let mut values = Vec::new();
            for (i, &(_, ty)) in fields.iter().enumerate() {
                let arg = env.get_object_array_element(args, i as i32)?;
                if ty == "Z" {
                    if !self.is_instance_of(env, &arg, "java/lang/Boolean")? {
                        return Ok(None);
                    }
                } else if !arg.is_null() {
                    if !self.is_instance_of(env, &arg, ty)? {
                        return Ok(None);
                    }
                    if ty != STRING && ty != PRESSURE {
                        let v = self.decode_value(env, &arg, &descriptor(ty))?;
                        Door::Host.refuse_placeholder_arguments(&[v])?;
                    }
                }
                values.push(arg);
            }
            for (&(field, ty), arg) in fields.iter().zip(&values) {
                let value = if ty == "Z" {
                    JValue::Bool(u8::from(
                        env.call_method(arg, "booleanValue", "()Z", &[])?.z()?,
                    ))
                } else {
                    JValue::Object(arg)
                };
                env.set_field(recv, field, descriptor(ty), value)?;
            }
            // A mod's own set or wood type answers for its components from here on, unless one
            // is a boolean that a counted call may have given (its `false` is not the game's).
            if matches!(owner, SET | WOOD)
                && let Some(id) = self.handles.id(object)
                && (fields.iter().all(|&(_, ty)| ty != "Z")
                    || !self.backend.host().is_counted_numeric_answered())
            {
                self.handles.mark_equipment(id, true);
            }
            self.backend.host_calls += 1;
            return Ok(Some(Produced::Value(
                Value::Void,
                Arc::clone(&route.result),
            )));
        }
        if arity == 0
            && self.handles.id(object).is_some_and(|id| {
                self.handles.equipment(id)
                    || self.block_record_roots.values().any(|&root| root == id)
            })
            && let Some(&(field, ty)) = fields.iter().find(|&&(field, ty)| {
                field == r.name && r.descriptor == format!("(){}", descriptor(ty))
            })
        {
            self.backend.host_calls += 1;
            let value = env.get_field(recv, field, descriptor(ty))?;
            return Ok(Some(if ty == "Z" {
                Produced::Value(Value::Int(i32::from(value.z()?)), Arc::clone(&route.result))
            } else {
                Produced::GlobalObject(value.l()?)
            }));
        }
        Ok(None)
    }
}

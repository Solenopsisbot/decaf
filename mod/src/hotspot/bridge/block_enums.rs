//! 26.3 methods whose operands are already JVM constants, and whose results are such
//! constants or a library object over them.
//! Match the live parent field, so a name in another loader cannot qualify.
use super::*;

const VARIANT: &str = "net/minecraft/data/BlockFamily$Variant";
const ARMOR: &str = "net/minecraft/world/item/equipment/ArmorType";
const DYE: &str = "net/minecraft/world/item/DyeColor";
const SLOT: &str = "net/minecraft/world/entity/EquipmentSlot";
const GROUP: &str = "net/minecraft/world/entity/EquipmentSlotGroup";
const PLANE: &str = "net/minecraft/core/Direction$Plane";
const DIRECTION: &str = "net/minecraft/core/Direction";
const ITERATORS: &str = "com/google/common/collect/Iterators";
const ARRAY_ITERATOR: &str = "com/google/common/collect/Iterators$ArrayItr";

// BlockFamily.Variant.<clinit> passes the recipeGroup literal as the
// third constructor argument. Notably the CUSTOM variants reuse literals.
const RECIPES: &[(&str, &str)] = &[
    ("BUTTON", "button"),
    ("CARPET", "carpet"),
    ("CHISELED", "chiseled"),
    ("CRACKED", "cracked"),
    ("CUT", "cut"),
    ("DOOR", "door"),
    ("CUSTOM_FENCE", "fence"),
    ("FENCE", "fence"),
    ("CUSTOM_FENCE_GATE", "fence_gate"),
    ("FENCE_GATE", "fence_gate"),
    ("CUSTOM_HANGING_SIGN", "hanging_sign"),
    ("HANGING_SIGN", "hanging_sign"),
    ("LOG", "log"),
    ("STRIPPED_LOG", "stripped_log"),
    ("MOSAIC", "mosaic"),
    ("SIGN", "sign"),
    ("SLAB", "slab"),
    ("STAIRS", "stairs"),
    ("PRESSURE_PLATE", "pressure_plate"),
    ("POLISHED", "polished"),
    ("TRAPDOOR", "trapdoor"),
    ("WALL", "wall"),
    ("WALL_SIGN", "wall_sign"),
    ("CUSTOM_WALL_HANGING_SIGN", "wall_hanging_sign"),
    ("WALL_HANGING_SIGN", "wall_hanging_sign"),
    ("BRICKS", "bricks"),
    ("COBBLED", "cobbled"),
    ("TILES", "tiles"),
    ("PILLAR", "pillar"),
];

// EquipmentSlotGroup$1 maps these slots to cases 1..8 in bySlot.
// Each arm loads the corresponding same-named EquipmentSlotGroup field.
const SLOTS: &[&str] = &[
    "MAINHAND", "OFFHAND", "FEET", "LEGS", "CHEST", "HEAD", "BODY", "SADDLE",
];

impl State {
    fn block_enum_name(
        &mut self,
        env: &mut JNIEnv,
        obj: &JObject,
        owner: &str,
    ) -> Result<Option<String>, Fail> {
        if obj.is_null() || !self.is_instance_of(env, obj, owner)? {
            return Ok(None);
        }
        let name = JString::from(
            env.call_method(obj, "name", "()Ljava/lang/String;", &[])?
                .l()?,
        );
        let name = string_value(env, &name)?;
        let desc = format!("L{owner};");
        if !self.routes.fact_static_field(owner, &name, &desc)
            || !self
                .facts
                .class(owner)
                .is_some_and(|c| c.is_enum && c.constants().any(|n| n == name))
        {
            return Ok(None);
        }
        self.require_initialized(owner)?;
        let field = env.get_static_field(owner, &name, desc)?.l()?;
        Ok(env.is_same_object(obj, &field)?.then_some(name))
    }

    fn direction_array<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        faces: &[&str],
    ) -> Result<Option<JObjectArray<'l>>, Fail> {
        let desc = format!("L{DIRECTION};");
        if !faces
            .iter()
            .all(|face| self.routes.fact_static_field(DIRECTION, face, &desc))
        {
            return Ok(None);
        }
        self.require_initialized(DIRECTION)?;
        let array = env.new_object_array(faces.len() as i32, DIRECTION, JObject::null())?;
        for (index, face) in (0..).zip(faces) {
            let constant = env.get_static_field(DIRECTION, *face, &desc)?.l()?;
            if constant.is_null() {
                return Ok(None);
            }
            env.set_object_array_element(&array, index, &constant)?;
            env.delete_local_ref(constant)?;
        }
        Ok(Some(array))
    }

    pub(super) fn block_enum_answer<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        route: &Route,
        recv: &JObject,
        args: Option<&JObjectArray>,
    ) -> Result<Option<JObject<'l>>, Fail> {
        let r = &route.member;
        if !matches!(
            r.owner.as_str(),
            VARIANT | GROUP | ARMOR | DYE | PLANE | DIRECTION
        ) || !self.facts.pinned_fabric_surface()
            || !self.routes.uses_facts(&self.facts)
        {
            return Ok(None);
        }
        let args = args.filter(|v| !v.is_null());
        let count = args.map_or(Ok(0), |a| env.get_array_length(a))?;
        let answer = match (
            route.kind,
            r.owner.as_str(),
            r.name.as_str(),
            r.descriptor.as_str(),
            count,
        ) {
            // ArmorType.getName reads the string literal stored by
            // <clinit> at 12, 32, 52, 72 and 92 respectively.
            (RouteKind::Virtual, ARMOR, "getName", "()Ljava/lang/String;", 0) => {
                let Some(name) = self.block_enum_name(env, recv, ARMOR)? else {
                    return Ok(None);
                };
                let literal = match name.as_str() {
                    "HELMET" => "helmet",
                    "CHESTPLATE" => "chestplate",
                    "LEGGINGS" => "leggings",
                    "BOOTS" => "boots",
                    "BODY" => "body",
                    _ => return Ok(None),
                };
                intern_string(env, literal)?
            }
            // All three bodies are `aload_0; getfield name; areturn`. The
            // constructor's 12..14 is the only store of that final field, from
            // the literal <clinit> passes fourth (`ldc "white"` at 9, ...),
            // so the answer is the interned literal, not `Enum.name()`.
            // A selected Mixin that may change any of that leaves it counted.
            (
                RouteKind::Virtual,
                DYE,
                "toString" | "getName" | "getSerializedName",
                "()Ljava/lang/String;",
                0,
            ) if self.backend.host().game_class_exact(DYE) => {
                let Some(name) = self.block_enum_name(env, recv, DYE)? else {
                    return Ok(None);
                };
                let Some((_, literal, _)) = StdHost::DYE_COMPONENTS
                    .into_iter()
                    .find(|(constant, _, _)| *constant == name)
                else {
                    return Ok(None);
                };
                intern_string(env, literal)?
            }
            (RouteKind::Virtual, VARIANT, "getRecipeGroup", "()Ljava/lang/String;", 0) => {
                let Some(name) = self.block_enum_name(env, recv, VARIANT)? else {
                    return Ok(None);
                };
                let Some((_, group)) = RECIPES.iter().find(|(field, _)| *field == name) else {
                    return Ok(None);
                };
                intern_string(env, group)?
            }
            (
                RouteKind::Static,
                GROUP,
                "bySlot",
                "(Lnet/minecraft/world/entity/EquipmentSlot;)Lnet/minecraft/world/entity/EquipmentSlotGroup;",
                1,
            ) if recv.is_null() => {
                let input = env.get_object_array_element(args.expect("one argument"), 0)?;
                let Some(name) = self.block_enum_name(env, &input, SLOT)? else {
                    return Ok(None);
                };
                let desc = format!("L{GROUP};");
                if !SLOTS.contains(&name.as_str())
                    || !self.routes.fact_static_field(GROUP, &name, &desc)
                {
                    return Ok(None);
                }
                self.require_initialized(GROUP)?;
                let result = env.get_static_field(GROUP, name, desc)?.l()?;
                if result.is_null() {
                    return Ok(None);
                }
                result
            }
            (RouteKind::Static, DIRECTION, "stream", "()Ljava/util/stream/Stream;", 0) => {
                let Some(faces) = self.backend.host().direction_stream_faces() else {
                    return Ok(None);
                };
                let Some(array) = self.direction_array(env, faces)? else {
                    return Ok(None);
                };
                env.call_static_method(
                    "java/util/stream/Stream",
                    "of",
                    "([Ljava/lang/Object;)Ljava/util/stream/Stream;",
                    &[JValue::Object(&array)],
                )?
                .l()?
            }
            // `Iterators.forArray(this.faces)` and nothing else. The launch's
            // own Guava makes the iterator, so its class, its cursor and what
            // `next` and `remove` throw are Guava's. Each call makes a new one.
            (RouteKind::Virtual, PLANE, "iterator", "()Ljava/util/Iterator;", 0) => {
                let Some(name) = self.block_enum_name(env, recv, PLANE)? else {
                    return Ok(None);
                };
                let Some(faces) = self.backend.host().direction_plane_faces(&name) else {
                    return Ok(None);
                };
                self.require_initialized(ITERATORS)?;
                self.require_initialized(ARRAY_ITERATOR)?;
                let Some(array) = self.direction_array(env, faces)? else {
                    return Ok(None);
                };
                env.call_static_method(
                    ITERATORS,
                    "forArray",
                    "([Ljava/lang/Object;)Lcom/google/common/collect/UnmodifiableIterator;",
                    &[JValue::Object(&array)],
                )?
                .l()?
            }
            _ => return Ok(None),
        };
        self.backend.host_calls += 1;
        Ok(Some(answer))
    }
}

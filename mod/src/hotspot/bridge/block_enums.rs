//! 26.3 methods whose operands are already JVM constants, and whose results are such
//! constants or a library object over them. Also `BlockFamilies.getFamily` and `BlockFamily.get`,
//! whose variant is such a constant (horizon-native-java `block_families.rs`).
//! Match the live parent field, so a name in another loader cannot qualify.
use super::*;

const VARIANT: &str = "net/minecraft/data/BlockFamily$Variant";
const FAMILY: &str = "net/minecraft/data/BlockFamily";
const FAMILIES: &str = "net/minecraft/data/BlockFamilies";
const FAMILY_DESC: &str = "Lnet/minecraft/data/BlockFamily;";
const BLOCK_DESC: &str = "Lnet/minecraft/world/level/block/Block;";
const GET_FAMILY: &str =
    "(Lnet/minecraft/world/level/block/Block;)Lnet/minecraft/data/BlockFamily;";
const GET_MEMBER: &str =
    "(Lnet/minecraft/data/BlockFamily$Variant;)Lnet/minecraft/world/level/block/Block;";
const ARMOR: &str = "net/minecraft/world/item/equipment/ArmorType";
const DYE: &str = "net/minecraft/world/item/DyeColor";
const REPRESENTABLE: &str = "net/minecraft/util/StringRepresentable";
const ENUM_CODEC: &str = "net/minecraft/util/StringRepresentable$EnumCodec";
const SLOT: &str = "net/minecraft/world/entity/EquipmentSlot";
const GROUP: &str = "net/minecraft/world/entity/EquipmentSlotGroup";
const PACK: &str = "net/minecraft/server/packs/PackType";
const PLANE: &str = "net/minecraft/core/Direction$Plane";
const DIRECTION: &str = "net/minecraft/core/Direction";
const GAME_TYPE: &str = "net/minecraft/world/level/GameType";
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

/// Whether entering `member` puts a family in `BlockFamilies`' private map. In 26.3 only
/// `familyBuilder` does, which Fabric's data generation API makes public. How the call ends does
/// not matter, since a call Decaf refuses is one the game runs.
pub(super) fn adds_family(member: &MethodRef) -> bool {
    member.owner == FAMILIES && member.name == "familyBuilder"
}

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

    /// Whether `DyeColor.getId` of a live constant is answered exactly now. In 26.3 its body is
    /// `aload_0; getfield id; ireturn`, and the constructor's 6..8 is the only store of that final
    /// field, from the `int` `<clinit>` passes third (`iconst_0` at 8, ...). A selected Mixin that
    /// may change any of that leaves it counted. `own_tag_ints.rs` asks too, before it takes such
    /// an id as proven.
    pub(super) fn dye_ids_open(&mut self) -> bool {
        self.facts.pinned_fabric_surface()
            && self.routes.uses_facts(&self.facts)
            && self.backend.host().game_class_exact(DYE)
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
            VARIANT
                | FAMILIES
                | FAMILY
                | GROUP
                | ARMOR
                | DYE
                | PACK
                | PLANE
                | DIRECTION
                | GAME_TYPE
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
            // `DYE_COMPONENTS` is in declaration order, and each constant's id is its place there.
            (RouteKind::Virtual, DYE, "getId", "()I", 0) if self.dye_ids_open() => {
                let Some(name) = self.block_enum_name(env, recv, DYE)? else {
                    return Ok(None);
                };
                let Some(id) = (0..)
                    .zip(StdHost::DYE_COMPONENTS)
                    .find_map(|(id, (constant, _, _))| (constant == name).then_some(id))
                else {
                    return Ok(None);
                };
                boxed_int(env, id)?
            }
            // `aload_0; getfield mapColor` (and `terracottaColor`), stored once from the `MapColor`
            // constant `<clinit>` passes fifth and sixth.
            (
                RouteKind::Virtual,
                DYE,
                "getMapColor" | "getTerracottaColor",
                "()Lnet/minecraft/world/level/material/MapColor;",
                0,
            ) if self.backend.host().game_class_exact(DYE) => {
                let Some(name) = self.block_enum_name(env, recv, DYE)? else {
                    return Ok(None);
                };
                let terracotta = r.name == "getTerracottaColor";
                let Some(color) = self.backend.host().dye_map_color(&name, terracotta) else {
                    return Ok(None);
                };
                self.encode_value(env, color, "Lnet/minecraft/world/level/material/MapColor;")?
            }
            // `CODEC.byName(name)`, or the second argument for its null. The codec of an enum with
            // no more than 16 constants walks `values()` for `getSerializedName().equals(name)`,
            // so a null or unknown name gives the fallback.
            (
                RouteKind::Static,
                DYE,
                "byName",
                "(Ljava/lang/String;Lnet/minecraft/world/item/DyeColor;)Lnet/minecraft/world/item/DyeColor;",
                2,
            ) if recv.is_null()
                && [DYE, REPRESENTABLE, ENUM_CODEC]
                    .iter()
                    .all(|class| self.backend.host().game_class_exact(class)) =>
            {
                let args = args.expect("two arguments");
                let name = env.get_object_array_element(args, 0)?;
                let fallback = env.get_object_array_element(args, 1)?;
                if !fallback.is_null() && self.block_enum_name(env, &fallback, DYE)?.is_none() {
                    return Ok(None);
                }
                let known = if name.is_null() {
                    None
                } else {
                    let name = string_value(env, &JString::from(name))?;
                    StdHost::DYE_COMPONENTS
                        .into_iter()
                        .find(|(_, literal, _)| *literal == name)
                };
                match known {
                    Some((constant, _, _)) => {
                        let desc = format!("L{DYE};");
                        if !self.routes.fact_static_field(DYE, constant, &desc) {
                            return Ok(None);
                        }
                        self.require_initialized(DYE)?;
                        env.get_static_field(DYE, constant, desc)?.l()?
                    }
                    None => fallback,
                }
            }
            // The body is `aload_0; getfield directory; areturn`. The constructor's 6..8 is the
            // only store of that final field, from the literal <clinit> passes third (`ldc
            // "assets"` at 7, `ldc "data"` at 22). A selected Mixin that may change any of that,
            // and a constant one added, leave it counted.
            (RouteKind::Virtual, PACK, "getDirectory", "()Ljava/lang/String;", 0)
                if self.backend.host().game_class_exact(PACK) =>
            {
                let Some(name) = self.block_enum_name(env, recv, PACK)? else {
                    return Ok(None);
                };
                let literal = match name.as_str() {
                    "CLIENT_RESOURCES" => "assets",
                    "SERVER_DATA" => "data",
                    _ => return Ok(None),
                };
                intern_string(env, literal)?
            }
            // The body is `aload_0; getfield id; ireturn`. The constructor's 6..8 is the only store
            // of that final field, from the `int` <clinit> passes third (`iconst_0` at 7,
            // `iconst_1` at 23, `iconst_2` at 39, `iconst_3` at 55). A selected Mixin that may
            // change any of that, and a constant one added, leave it counted.
            (RouteKind::Virtual, GAME_TYPE, "getId", "()I", 0)
                if self.backend.host().game_class_exact(GAME_TYPE) =>
            {
                let Some(name) = self.block_enum_name(env, recv, GAME_TYPE)? else {
                    return Ok(None);
                };
                let id = match name.as_str() {
                    "SURVIVAL" => 0,
                    "CREATIVE" => 1,
                    "ADVENTURE" => 2,
                    "SPECTATOR" => 3,
                    _ => return Ok(None),
                };
                boxed_int(env, id)?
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
            // `MAP.get(block)`, `null` for the base of no family. An unproven block, a Mixin that
            // may change the families and a family added since leave it counted.
            (RouteKind::Static, FAMILIES, "getFamily", GET_FAMILY, 1)
                if recv.is_null() && !self.backend.block_family_added =>
            {
                let input = env.get_object_array_element(args.expect("one argument"), 0)?;
                let block = self.decode_value(env, &input, "Ljava/lang/Object;")?;
                let Some(family) = self.backend.host().block_family(&block) else {
                    return Ok(None);
                };
                self.encode_value(env, family, FAMILY_DESC)?
            }
            // `variants.get(variant)` of a family answered above. A mod's own family stays counted.
            (RouteKind::Virtual, FAMILY, "get", GET_MEMBER, 1) if !recv.is_null() => {
                let input = env.get_object_array_element(args.expect("one argument"), 0)?;
                let Some(variant) = self.block_enum_name(env, &input, VARIANT)? else {
                    return Ok(None);
                };
                let family = self.decode_value(env, recv, "Ljava/lang/Object;")?;
                let Some(block) = self.backend.host().block_family_member(&family, &variant) else {
                    return Ok(None);
                };
                self.encode_value(env, block, BLOCK_DESC)?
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

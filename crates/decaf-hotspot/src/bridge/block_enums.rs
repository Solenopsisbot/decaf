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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vm::{Vm, VmConfig};
    use horizon_native_java::{GameMixins, LaunchMixinDecisions, Selection};
    use std::process::Command;

    // javap of 26.3 DyeColor.<clinit>: each constant's name and fourth argument.
    const LITERALS: [(&str, &str); 16] = [
        ("WHITE", "white"),
        ("ORANGE", "orange"),
        ("MAGENTA", "magenta"),
        ("LIGHT_BLUE", "light_blue"),
        ("YELLOW", "yellow"),
        ("LIME", "lime"),
        ("PINK", "pink"),
        ("GRAY", "gray"),
        ("LIGHT_GRAY", "light_gray"),
        ("CYAN", "cyan"),
        ("PURPLE", "purple"),
        ("BLUE", "blue"),
        ("BROWN", "brown"),
        ("GREEN", "green"),
        ("RED", "red"),
        ("BLACK", "black"),
    ];
    const GETTERS: [&str; 3] = ["toString", "getName", "getSerializedName"];

    fn dye<'l>(env: &mut JNIEnv<'l>, field: &str) -> JObject<'l> {
        env.get_static_field(DYE, field, format!("L{DYE};"))
            .unwrap()
            .l()
            .unwrap()
    }

    fn text<'l>(env: &mut JNIEnv<'l>, dye: &JObject, getter: &str) -> Result<JObject<'l>, String> {
        env.call_method(dye, getter, "()Ljava/lang/String;", &[])
            .and_then(|v| v.l())
            .map_err(|_| crate::java_error(env))
    }

    fn count() -> usize {
        with(|s| s.backend.host().unknown_host_call_count())
    }

    /// Run `body` in a session on the pinned shims, in a process of its own: a process
    /// holds one HotSpot VM. `test` is the calling test's name.
    fn on_pinned_shims(test: &str, body: impl FnOnce(&mut JNIEnv) -> Result<(), String>) {
        let (Ok(shims), Ok(cp)) = (
            std::env::var("DECAF_MODMETA_SHIMS"),
            std::env::var("DECAF_FABRIC_CP"),
        ) else {
            crate::test_skip::skip_missing(
                test,
                "needs DECAF_MODMETA_SHIMS and DECAF_FABRIC_CP",
                &["DECAF_REQUIRE_MODMETA"],
            );
            return;
        };
        if std::env::var_os("DECAF_BLOCK_ENUM_CHILD").is_none() {
            let name = format!("{}::{test}", module_path!().split_once("::").unwrap().1);
            // A refused enum field remains bound to the JVM object. Test each
            // synthetic selection with a new session, as on a new launch.
            let cases = match test {
                "plane_iterators_walk_the_live_directions" => 6,
                "dye_ids_are_the_constructor_arguments" => 5,
                "pack_directories_are_the_constructor_arguments" => 5,
                "game_type_ids_are_the_constructor_arguments" => 5,
                "mixed_dye_names_and_set_type_builders_are_counted" => 6,
                "sound_types_hash_by_identity_unless_mixed" => 7,
                _ => 1,
            };
            for case in 0..cases {
                let output = Command::new(std::env::current_exe().unwrap())
                    .args(["--exact", &name, "--include-ignored", "--nocapture"])
                    .env("DECAF_BLOCK_ENUM_CHILD", case.to_string())
                    .output()
                    .unwrap();
                let stdout = String::from_utf8_lossy(&output.stdout);
                assert!(
                    output.status.success() && stdout.contains("1 passed"),
                    "{stdout}\n{}",
                    String::from_utf8_lossy(&output.stderr)
                );
            }
            return;
        }
        let facts = Facts::read(&format!("{shims}/facts.txt")).unwrap();
        assert!(facts.pinned_fabric_surface());
        let cp = std::iter::once(format!("{shims}/shims.jar"))
            .chain(
                cp.split(':')
                    .filter(|p| !p.is_empty() && !p.ends_with("shims-fabric.jar"))
                    .map(str::to_owned),
            )
            .collect::<Vec<_>>()
            .join(":");
        let vm = Vm::create(&VmConfig::from_env(&cp).unwrap()).unwrap();
        let mut attachment = vm.attach().unwrap();
        // SAFETY: every JNI reference stays inside this test attachment.
        let mut env = unsafe { attachment.raw_env() };
        let result = scope(&mut env, |env| {
            crate::sandbox::register(env)?;
            let _session = install(State::try_new(StdHost::with_counted_history(), facts)?);
            body(env)
        });
        attachment.detach().unwrap();
        // SAFETY: the only attachment is gone.
        unsafe { vm.destroy() }.unwrap();
        result.unwrap();
    }

    fn incomplete(class: &str) -> GameMixins {
        let mut selection = Selection::default();
        selection.mark_incomplete(&[class.to_owned()].into());
        GameMixins::Selected(selection.into())
    }

    /// A selected Mixin that may change `DyeColor`, its codec, a set type or Fabric's builder
    /// leaves `DyeColor.byName` and `BlockSetTypeBuilder.copyOf` counted.
    #[test]
    #[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
    fn mixed_dye_names_and_set_type_builders_are_counted() {
        const SET: &str = "net/minecraft/world/level/block/state/properties/BlockSetType";
        const BUILDER: &str =
            "net/fabricmc/fabric/api/object/builder/v1/block/type/BlockSetTypeBuilder";
        on_pinned_shims("mixed_dye_names_and_set_type_builders_are_counted", |env| {
            let index: usize = std::env::var("DECAF_BLOCK_ENUM_CHILD")
                .unwrap()
                .parse()
                .unwrap();
            let (mixed, names, builders) = [
                (ARMOR, true, true),
                (DYE, false, true),
                (REPRESENTABLE, false, true),
                (ENUM_CODEC, false, true),
                (SET, true, false),
                (BUILDER, true, false),
            ][index];
            let oak = env
                .call_static_method(SET, "$decaf$get$OAK", format!("()L{SET};"), &[])
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            with(|s| s.backend.host().install_game_mixins(incomplete(mixed)));
            let name = env.new_string("lime").unwrap();
            let before = count();
            let found = env
                .call_static_method(
                    DYE,
                    "byName",
                    format!("(Ljava/lang/String;L{DYE};)L{DYE};"),
                    &[JValue::Object(&name), JValue::Object(&JObject::null())],
                )
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env));
            if names {
                let lime = dye(env, "LIME");
                assert!(env.is_same_object(found?, lime).unwrap(), "{mixed}");
                assert_eq!(count(), before, "{mixed}");
            } else {
                let error = found.unwrap_err();
                assert!(error.contains("DyeColor#byName"), "{mixed}: {error}");
                assert_eq!(count(), before + 1, "{mixed}");
            }
            let before = count();
            let copy = env.call_static_method(
                BUILDER,
                "copyOf",
                format!("(L{SET};)L{BUILDER};"),
                &[JValue::Object(&oak)],
            );
            assert_eq!(count() - before, usize::from(!builders), "{mixed}");
            if builders {
                let copy = copy
                    .and_then(|v| v.l())
                    .map_err(|_| crate::java_error(env))?;
                assert!(!copy.is_null());
            } else if copy.is_err() {
                crate::java_error(env);
            }
            Ok(())
        });
    }

    /// Every constant's three text getters on the pinned shims, then the Mixin
    /// selections that may change them, and a getter nothing here answers.
    #[test]
    #[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
    fn dye_text_is_the_constants_own_literal() {
        on_pinned_shims("dye_text_is_the_constants_own_literal", |env| {
            for (field, literal) in LITERALS {
                let constant = dye(env, field);
                let expected = intern_string(env, literal).unwrap();
                for getter in GETTERS {
                    for _ in 0..2 {
                        let answer = text(env, &constant, getter)?;
                        assert!(
                            env.is_same_object(&answer, &expected).unwrap(),
                            "{field}.{getter}"
                        );
                    }
                }
                // Farmer's Delight names its wall signs through String.valueOf.
                let answer = env
                    .call_static_method(
                        "java/lang/String",
                        "valueOf",
                        "(Ljava/lang/Object;)Ljava/lang/String;",
                        &[JValue::Object(&constant)],
                    )
                    .and_then(|v| v.l())
                    .map_err(|_| crate::java_error(env))?;
                assert!(env.is_same_object(&answer, &expected).unwrap(), "{field}");
            }
            assert_eq!(count(), 0);

            let constant = dye(env, "LIGHT_BLUE");
            let expected = intern_string(env, "light_blue").unwrap();
            for (selection, exact) in [
                (GameMixins::Pending, false),
                (incomplete(DYE), false),
                (incomplete(ARMOR), true),
                (GameMixins::Selected(Default::default()), true),
            ] {
                with(|s| s.backend.host().install_game_mixins(selection));
                for getter in GETTERS {
                    let before = count();
                    let answer = text(env, &constant, getter);
                    if exact {
                        assert!(env.is_same_object(&answer?, &expected).unwrap(), "{getter}");
                        assert_eq!(count(), before, "{getter}");
                    } else {
                        let error = answer.unwrap_err();
                        assert!(error.contains(&format!("DyeColor#{getter}()")), "{error}");
                        assert_eq!(count(), before + 1, "{getter}");
                    }
                }
            }

            // Knowing the constant answers no other member.
            let before = count();
            if env
                .call_method(&constant, "getTextColor", "()I", &[])
                .is_err()
            {
                crate::java_error(env);
            }
            assert!(count() > before);
            Ok(())
        });
    }

    /// `DyeColor.getId` or `GameType.getId`.
    fn enum_id(env: &mut JNIEnv, constant: &JObject) -> Result<i32, String> {
        env.call_method(constant, "getId", "()I", &[])
            .and_then(|v| v.i())
            .map_err(|_| crate::java_error(env))
    }

    /// Every constant's id on the pinned shims, then the Mixin selections that may change one.
    #[test]
    #[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
    fn dye_ids_are_the_constructor_arguments() {
        on_pinned_shims("dye_ids_are_the_constructor_arguments", |env| {
            // javap of 26.3 DyeColor.<clinit>: each constant's third argument.
            const IDS: [(&str, i32); 16] = [
                ("WHITE", 0),
                ("ORANGE", 1),
                ("MAGENTA", 2),
                ("LIGHT_BLUE", 3),
                ("YELLOW", 4),
                ("LIME", 5),
                ("PINK", 6),
                ("GRAY", 7),
                ("LIGHT_GRAY", 8),
                ("CYAN", 9),
                ("PURPLE", 10),
                ("BLUE", 11),
                ("BROWN", 12),
                ("GREEN", 13),
                ("RED", 14),
                ("BLACK", 15),
            ];
            for (field, id) in IDS {
                let constant = dye(env, field);
                for _ in 0..2 {
                    assert_eq!(enum_id(env, &constant)?, id, "{field}");
                }
            }
            assert_eq!(count(), 0);
            assert!(with(|s| s.dye_ids_open()));

            let hooked = || {
                let rows = [("demo/DyeEdit".to_owned(), [DYE.to_owned()].into())].into();
                GameMixins::Selected(Selection::build(&rows, vec![], &|_| None).into())
            };
            let clean = LaunchMixinDecisions::default;
            let edit = LaunchMixinDecisions::parse(&[format!("demo/DyeEdit\t1\t{DYE}")])?;
            let index: usize = std::env::var("DECAF_BLOCK_ENUM_CHILD")
                .unwrap()
                .parse()
                .unwrap();
            let (case, decisions, selection, exact) = [
                ("pending", clean(), GameMixins::Pending, false),
                ("dye unknown", clean(), incomplete(DYE), false),
                ("dye mixed", edit, hooked(), false),
                ("other class unknown", clean(), incomplete(ARMOR), true),
                (
                    "none",
                    clean(),
                    GameMixins::Selected(Default::default()),
                    true,
                ),
            ]
            .into_iter()
            .nth(index)
            .unwrap();
            with(|s| {
                let host = s.backend.host();
                host.set_launch_mixin_decisions(decisions);
                host.install_game_mixins(selection);
            });
            assert_eq!(with(|s| s.dye_ids_open()), exact, "{case}");
            // WHITE's id is also what a counted call makes up, so it must refuse as well.
            for (field, id) in [("WHITE", 0), ("BROWN", 12)] {
                let constant = dye(env, field);
                let before = count();
                let answer = enum_id(env, &constant);
                if exact {
                    assert_eq!(answer?, id, "{case}");
                    assert_eq!(count(), before, "{case}");
                } else {
                    let error = answer.unwrap_err();
                    assert!(error.contains("DyeColor#getId()"), "{case}: {error}");
                    assert_eq!(count(), before + 1, "{case}");
                }
            }

            // A constant's other numbers stay counted.
            for (field, getter) in [
                ("RED", "getTextColor"),
                ("LIME", "getFireworkColor"),
                ("CYAN", "getTextureDiffuseColor"),
            ] {
                let constant = dye(env, field);
                let before = count();
                if env.call_method(&constant, getter, "()I", &[]).is_err() {
                    crate::java_error(env);
                }
                assert!(count() > before, "{getter}");
            }
            Ok(())
        });
    }

    /// Both constants' directories on the pinned shims, then the Mixin selections that may
    /// change one, and an object that only has a constant's name.
    #[test]
    #[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
    fn pack_directories_are_the_constructor_arguments() {
        on_pinned_shims("pack_directories_are_the_constructor_arguments", |env| {
            // javap of 26.3 PackType.<clinit>: each constant's third argument.
            const DIRECTORIES: [(&str, &str); 2] =
                [("CLIENT_RESOURCES", "assets"), ("SERVER_DATA", "data")];
            let calls = with(|s| s.backend.host_calls);
            for (field, literal) in DIRECTORIES {
                let pack = constant(env, PACK, field);
                let expected = intern_string(env, literal).unwrap();
                for _ in 0..2 {
                    let answer = text(env, &pack, "getDirectory")?;
                    assert!(env.is_same_object(&answer, &expected).unwrap(), "{field}");
                }
            }
            assert_eq!(count(), 0);
            assert_eq!(with(|s| s.backend.host_calls), calls + 4);

            let hooked = || {
                let rows = [("demo/PackEdit".to_owned(), [PACK.to_owned()].into())].into();
                GameMixins::Selected(Selection::build(&rows, vec![], &|_| None).into())
            };
            let clean = LaunchMixinDecisions::default;
            let edit = LaunchMixinDecisions::parse(&[format!("demo/PackEdit\t1\t{PACK}")])?;
            let index: usize = std::env::var("DECAF_BLOCK_ENUM_CHILD")
                .unwrap()
                .parse()
                .unwrap();
            let (case, decisions, selection, exact) = [
                ("pending", clean(), GameMixins::Pending, false),
                ("pack unknown", clean(), incomplete(PACK), false),
                ("pack mixed", edit, hooked(), false),
                ("other class unknown", clean(), incomplete(ARMOR), true),
                (
                    "none",
                    clean(),
                    GameMixins::Selected(Default::default()),
                    true,
                ),
            ]
            .into_iter()
            .nth(index)
            .unwrap();
            with(|s| {
                let host = s.backend.host();
                host.set_launch_mixin_decisions(decisions);
                host.install_game_mixins(selection);
            });
            for (field, literal) in DIRECTORIES {
                let pack = constant(env, PACK, field);
                let expected = intern_string(env, literal).unwrap();
                let before = count();
                let answer = text(env, &pack, "getDirectory");
                if exact {
                    assert!(
                        env.is_same_object(&answer?, &expected).unwrap(),
                        "{case} {field}"
                    );
                    assert_eq!(count(), before, "{case} {field}");
                } else {
                    let error = answer.unwrap_err();
                    assert!(
                        error.contains("PackType#getDirectory()"),
                        "{case} {field}: {error}"
                    );
                    assert_eq!(count(), before + 1, "{case} {field}");
                }
            }

            // Another object with a constant's name is not that constant.
            if exact {
                let name = env.new_string("SERVER_DATA").unwrap();
                let other = env
                    .new_object(
                        PACK,
                        "(Ljava/lang/String;ILdecaf/rt/Marker;)V",
                        &[
                            JValue::Object(&name),
                            JValue::Int(1),
                            JValue::Object(&JObject::null()),
                        ],
                    )
                    .map_err(|_| crate::java_error(env))?;
                let before = count();
                assert!(text(env, &other, "getDirectory").is_err(), "{case}");
                assert!(count() > before, "{case}");
            }
            Ok(())
        });
    }

    /// Every game mode's id on the pinned shims, then the Mixin selections that may change one,
    /// an object that only has a constant's name, and a getter nothing here answers.
    /// CreativeCore writes `CREATIVE.getId()` when it saves its default config.
    #[test]
    #[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
    fn game_type_ids_are_the_constructor_arguments() {
        on_pinned_shims("game_type_ids_are_the_constructor_arguments", |env| {
            // javap of 26.3 GameType.<clinit>: each constant's third argument.
            const IDS: [(&str, i32); 4] = [
                ("SURVIVAL", 0),
                ("CREATIVE", 1),
                ("ADVENTURE", 2),
                ("SPECTATOR", 3),
            ];
            let calls = with(|s| s.backend.host_calls);
            for (field, id) in IDS {
                let mode = constant(env, GAME_TYPE, field);
                for _ in 0..2 {
                    assert_eq!(enum_id(env, &mode)?, id, "{field}");
                }
            }
            assert_eq!(count(), 0);
            assert_eq!(with(|s| s.backend.host_calls), calls + 8);

            let hooked = || {
                let rows = [("demo/ModeEdit".to_owned(), [GAME_TYPE.to_owned()].into())].into();
                GameMixins::Selected(Selection::build(&rows, vec![], &|_| None).into())
            };
            let clean = LaunchMixinDecisions::default;
            let edit = LaunchMixinDecisions::parse(&[format!("demo/ModeEdit\t1\t{GAME_TYPE}")])?;
            let index: usize = std::env::var("DECAF_BLOCK_ENUM_CHILD")
                .unwrap()
                .parse()
                .unwrap();
            let (case, decisions, selection, exact) = [
                ("pending", clean(), GameMixins::Pending, false),
                ("mode unknown", clean(), incomplete(GAME_TYPE), false),
                ("mode mixed", edit, hooked(), false),
                ("other class unknown", clean(), incomplete(ARMOR), true),
                (
                    "none",
                    clean(),
                    GameMixins::Selected(Default::default()),
                    true,
                ),
            ]
            .into_iter()
            .nth(index)
            .unwrap();
            with(|s| {
                let host = s.backend.host();
                host.set_launch_mixin_decisions(decisions);
                host.install_game_mixins(selection);
            });
            // SURVIVAL's id is also what a counted call makes up, so it must refuse as well.
            for (field, id) in IDS {
                let mode = constant(env, GAME_TYPE, field);
                let before = count();
                let answer = enum_id(env, &mode);
                if exact {
                    assert_eq!(answer?, id, "{case} {field}");
                    assert_eq!(count(), before, "{case} {field}");
                } else {
                    let error = answer.unwrap_err();
                    assert!(
                        error.contains("GameType#getId()"),
                        "{case} {field}: {error}"
                    );
                    assert_eq!(count(), before + 1, "{case} {field}");
                }
            }
            if !exact {
                return Ok(());
            }

            // Another object with a constant's name is not that constant.
            let name = env.new_string("CREATIVE").unwrap();
            let other = env
                .new_object(
                    GAME_TYPE,
                    "(Ljava/lang/String;ILdecaf/rt/Marker;)V",
                    &[
                        JValue::Object(&name),
                        JValue::Int(1),
                        JValue::Object(&JObject::null()),
                    ],
                )
                .map_err(|_| crate::java_error(env))?;
            let before = count();
            assert!(enum_id(env, &other).is_err(), "{case}");
            assert!(count() > before, "{case}");

            // The id says nothing about the constant's name.
            let mode = constant(env, GAME_TYPE, "SPECTATOR");
            let before = count();
            let error = text(env, &mode, "getName").unwrap_err();
            assert!(error.contains("GameType#getName()"), "{case}: {error}");
            assert_eq!(count(), before + 1, "{case}");
            Ok(())
        });
    }

    const SOUND: &str = "net/minecraft/world/level/block/SoundType";

    /// `owner.<field>` through the shim's own getter, as a mod's `getstatic` reads it.
    fn sound_constant<'l>(
        env: &mut JNIEnv<'l>,
        owner: &str,
        field: &str,
    ) -> Result<JObject<'l>, String> {
        env.call_static_method(
            owner,
            format!("$decaf$get${field}"),
            format!("()L{owner};"),
            &[],
        )
        .and_then(|v| v.l())
        .map_err(|_| crate::java_error(env))
    }

    fn hash(env: &mut JNIEnv, object: &JObject) -> Result<i32, String> {
        env.call_method(object, "hashCode", "()I", &[])
            .and_then(|v| v.i())
            .map_err(|_| crate::java_error(env))
    }

    fn identity_hash(env: &mut JNIEnv, object: &JObject) -> i32 {
        env.call_static_method(
            "java/lang/System",
            "identityHashCode",
            "(Ljava/lang/Object;)I",
            &[JValue::Object(object)],
        )
        .and_then(|v| v.i())
        .unwrap()
    }

    /// Sound Physics Remastered keys a `HashMap` by these constants. Their hash is the live
    /// object's own, and is counted again as soon as a Mixin may give the class another one.
    #[test]
    #[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
    fn sound_types_hash_by_identity_unless_mixed() {
        on_pinned_shims("sound_types_hash_by_identity_unless_mixed", |env| {
            let clean = LaunchMixinDecisions::default;
            let edit = || LaunchMixinDecisions::parse(&[format!("demo/SoundEdit\t1\t{SOUND}")]);
            let hooked = || {
                let rows = [("demo/SoundEdit".to_owned(), [SOUND.to_owned()].into())].into();
                GameMixins::Selected(Selection::build(&rows, vec![], &|_| None).into())
            };
            let none = || GameMixins::Selected(Selection::default().into());
            let index: usize = std::env::var("DECAF_BLOCK_ENUM_CHILD")
                .unwrap()
                .parse()
                .unwrap();
            let (case, launch, exact) = [
                ("no launch", None, true),
                ("pending", Some((clean(), GameMixins::Pending)), false),
                ("unknown", Some((clean(), incomplete(SOUND))), false),
                ("mixed", Some((edit()?, hooked())), false),
                ("only the launch lists it", Some((edit()?, none())), false),
                (
                    "other class unknown",
                    Some((clean(), incomplete(ARMOR))),
                    true,
                ),
                ("none", Some((clean(), none())), true),
            ]
            .into_iter()
            .nth(index)
            .unwrap();
            // Read first: a selection that may change `<clinit>` counts the field itself.
            let wood = sound_constant(env, SOUND, "WOOD")?;
            if let Some((decisions, selection)) = launch {
                with(|s| {
                    s.backend.follow_launch_mixin_decisions(decisions);
                    s.backend.host().install_game_mixins(selection);
                });
            }

            let before = count();
            if !exact {
                let error = hash(env, &wood).unwrap_err();
                assert!(
                    error.contains("counted opaque result: java/lang/Object#hashCode()I"),
                    "{case}: {error}"
                );
                assert_eq!(count(), before + 1, "{case}");
                return Ok(());
            }

            let expected = identity_hash(env, &wood);
            assert_eq!(hash(env, &wood)?, expected, "{case}");
            // The map a mod builds finds its entry again through a later read of the field.
            let map = env.new_object("java/util/HashMap", "()V", &[]).unwrap();
            for field in ["WOOD", "GRAVEL", "STONE"] {
                let key = sound_constant(env, SOUND, field)?;
                let name = env.new_string(field).unwrap();
                env.call_method(
                    &map,
                    "put",
                    "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;",
                    &[JValue::Object(&key), JValue::Object(&name)],
                )
                .map_err(|_| crate::java_error(env))?;
            }
            env.delete_local_ref(wood).unwrap();
            for _ in 0..3 {
                env.call_static_method("java/lang/System", "gc", "()V", &[])
                    .unwrap();
            }
            let again = sound_constant(env, SOUND, "WOOD")?;
            assert_eq!(hash(env, &again)?, expected, "{case}");
            let found = env
                .call_method(
                    &map,
                    "get",
                    "(Ljava/lang/Object;)Ljava/lang/Object;",
                    &[JValue::Object(&again)],
                )
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            let found: String = env.get_string((&found).into()).unwrap().into();
            assert_eq!(found, "WOOD", "{case}");
            assert_eq!(count(), before, "{case}");

            // A name 26.3 does not declare is no constant, and another class proves nothing.
            with(|s| {
                let mut kept = |kind, key: &str| {
                    s.keeps_sound_type_hash(&Value::Host(HostRef::new(kind, key)))
                };
                assert!(kept(HostKind::SoundType, "WOOD"), "{case}");
                assert!(!kept(HostKind::SoundType, "NOT_A_SOUND"), "{case}");
                assert!(!kept(HostKind::MapColor, "WOOD"), "{case}");
            });
            // The constant's hash says nothing about its sounds or volume.
            let error = env
                .call_method(&again, "getVolume", "()F", &[])
                .map_err(|_| crate::java_error(env))
                .unwrap_err();
            assert!(error.contains("SoundType#getVolume()F"), "{case}: {error}");
            assert_eq!(count(), before + 1, "{case}");
            Ok(())
        });
    }

    /// The captured constants alone prove nothing on a surface that is not the pinned one.
    #[test]
    fn a_sound_type_hash_needs_the_pinned_surface() {
        let mut state = State::new(StdHost::with_counted_history(), Facts::default());
        let wood = Value::Host(HostRef::new(HostKind::SoundType, "WOOD"));
        assert!(!state.keeps_sound_type_hash(&wood));
    }

    fn block<'l>(env: &mut JNIEnv<'l>, id: &str) -> JObject<'l> {
        let key = format!("game/block/minecraft:{id}");
        let value = Value::Host(HostRef::new(HostKind::GameRegistryObject, key));
        // The first block runs `Block`'s class initializer with the state given back, as every
        // native's encode does.
        retrying(env, |s, env| s.encode_value(env, value.clone(), BLOCK_DESC)).unwrap()
    }

    fn family<'l>(env: &mut JNIEnv<'l>, id: &str) -> Result<JObject<'l>, String> {
        let block = block(env, id);
        env.call_static_method(FAMILIES, "getFamily", GET_FAMILY, &[JValue::Object(&block)])
            .and_then(|v| v.l())
            .map_err(|_| crate::java_error(env))
    }

    fn member<'l>(
        env: &mut JNIEnv<'l>,
        family: &JObject,
        variant: &str,
    ) -> Result<JObject<'l>, String> {
        let variant = constant(env, VARIANT, variant);
        env.call_method(family, "get", GET_MEMBER, &[JValue::Object(&variant)])
            .and_then(|v| v.l())
            .map_err(|_| crate::java_error(env))
    }

    /// What Stoneworks does with a vanilla family: one Java object per family, whose members are
    /// the blocks' own objects or `null`. Then the calls that must stay counted.
    #[test]
    #[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
    fn vanilla_block_families_hold_the_blocks_own_objects() {
        on_pinned_shims(
            "vanilla_block_families_hold_the_blocks_own_objects",
            |env| {
                for (base, stairs, slab, wall) in [
                    ("stone", Some("stone_stairs"), Some("stone_slab"), None),
                    ("deepslate", None, None, None),
                    ("cut_sandstone", None, Some("cut_sandstone_slab"), None),
                    (
                        "nether_bricks",
                        Some("nether_brick_stairs"),
                        Some("nether_brick_slab"),
                        Some("nether_brick_wall"),
                    ),
                ] {
                    let first = family(env, base)?;
                    assert!(env.is_instance_of(&first, FAMILY).unwrap(), "{base}");
                    let again = family(env, base)?;
                    assert!(env.is_same_object(&first, &again).unwrap(), "{base}");
                    for (variant, id) in [("STAIRS", stairs), ("SLAB", slab), ("WALL", wall)] {
                        let answer = member(env, &first, variant)?;
                        let expected = match id {
                            Some(id) => block(env, id),
                            None => JObject::null(),
                        };
                        assert!(
                            env.is_same_object(&answer, &expected).unwrap(),
                            "{base} {variant}"
                        );
                    }
                }
                for base in ["smooth_stone", "calcite", "basalt", "netherrack"] {
                    assert!(family(env, base)?.is_null(), "{base}");
                }
                assert_eq!(count(), 0);

                // Wool has a family, made from a collection this does not answer from.
                let before = count();
                if let Err(error) = family(env, "white_wool") {
                    assert!(error.contains("BlockFamilies#getFamily"), "{error}");
                }
                assert_eq!(count(), before + 1);

                // One more family, whatever becomes of the call, and no lookup is proven.
                let stone = block(env, "stone");
                if env
                    .call_static_method(
                        FAMILIES,
                        "familyBuilder",
                        "(Lnet/minecraft/world/level/block/Block;)Lnet/minecraft/data/BlockFamily$Builder;",
                        &[JValue::Object(&stone)],
                    )
                    .is_err()
                {
                    crate::java_error(env);
                }
                let before = count();
                if let Err(error) = family(env, "smooth_stone") {
                    assert!(error.contains("BlockFamilies#getFamily"), "{error}");
                }
                assert_eq!(count(), before + 1);
                Ok(())
            },
        );
    }

    fn constant<'l>(env: &mut JNIEnv<'l>, owner: &str, field: &str) -> JObject<'l> {
        env.get_static_field(owner, field, format!("L{owner};"))
            .unwrap()
            .l()
            .unwrap()
    }

    fn iterator<'l>(env: &mut JNIEnv<'l>, plane: &JObject) -> Result<JObject<'l>, String> {
        env.call_method(plane, "iterator", "()Ljava/util/Iterator;", &[])
            .and_then(|v| v.l())
            .map_err(|_| crate::java_error(env))
    }

    fn has_next(env: &mut JNIEnv, iterator: &JObject) -> Result<bool, String> {
        env.call_method(iterator, "hasNext", "()Z", &[])
            .and_then(|v| v.z())
            .map_err(|_| crate::java_error(env))
    }

    fn next<'l>(env: &mut JNIEnv<'l>, iterator: &JObject) -> Result<JObject<'l>, String> {
        env.call_method(iterator, "next", "()Ljava/lang/Object;", &[])
            .and_then(|v| v.l())
            .map_err(|_| crate::java_error(env))
    }

    fn remove(env: &mut JNIEnv, iterator: &JObject) -> Result<(), String> {
        env.call_method(iterator, "remove", "()V", &[])
            .map(|_| ())
            .map_err(|_| crate::java_error(env))
    }

    #[test]
    #[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
    fn direction_stream_yields_each_live_constant_in_order() {
        on_pinned_shims(
            "direction_stream_yields_each_live_constant_in_order",
            |env| {
                let before = count();
                for _ in 0..2 {
                    let stream = env
                        .call_static_method(DIRECTION, "stream", "()Ljava/util/stream/Stream;", &[])
                        .and_then(|v| v.l())
                        .map_err(|_| crate::java_error(env))?;
                    let array = env
                        .call_method(&stream, "toArray", "()[Ljava/lang/Object;", &[])
                        .and_then(|v| v.l())
                        .map_err(|_| crate::java_error(env))?;
                    let array = JObjectArray::from(array);
                    assert_eq!(env.get_array_length(&array).unwrap(), 6);
                    for (i, name) in (0..).zip(["DOWN", "UP", "NORTH", "SOUTH", "WEST", "EAST"]) {
                        let obj = env.get_object_array_element(&array, i).unwrap();
                        let expected = constant(env, DIRECTION, name);
                        assert!(env.is_same_object(obj, expected).unwrap());
                    }
                }
                assert_eq!(count(), before);
                with(|s| s.backend.host().install_game_mixins(GameMixins::Pending));
                let _ =
                    env.call_static_method(DIRECTION, "stream", "()Ljava/util/stream/Stream;", &[]);
                if env.exception_check().unwrap() {
                    env.exception_clear().unwrap();
                }
                assert_eq!(count(), before + 1);
                Ok(())
            },
        );
    }

    /// Both planes on the pinned shims: the live constants in `<clinit>`'s order, Guava's
    /// own ends and refusals, a new cursor per call, then the selections that leave the
    /// call counted, and a method of the plane nothing here answers.
    #[test]
    #[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
    fn plane_iterators_walk_the_live_directions() {
        on_pinned_shims("plane_iterators_walk_the_live_directions", |env| {
            const GUAVA: &str = "com/google/common/collect/UnmodifiableListIterator";
            const EXHAUSTED: &str = "java.util.NoSuchElementException";
            const UNSUPPORTED: &str = "java.lang.UnsupportedOperationException";
            let calls = with(|s| s.backend.host_calls);
            // javap of 26.3 Direction$Plane.<clinit>, 12..34 and 69..76.
            for (plane, faces) in [
                ("HORIZONTAL", &["NORTH", "EAST", "SOUTH", "WEST"][..]),
                ("VERTICAL", &["UP", "DOWN"][..]),
            ] {
                let plane = constant(env, PLANE, plane);
                let walked = iterator(env, &plane)?;
                let untouched = iterator(env, &plane)?;
                assert!(env.is_instance_of(&walked, GUAVA).unwrap());
                assert!(!env.is_same_object(&walked, &untouched).unwrap());
                assert_eq!(remove(env, &walked).unwrap_err(), UNSUPPORTED);
                for face in faces {
                    assert!(has_next(env, &walked)?, "{face}");
                    let answer = next(env, &walked)?;
                    let expected = constant(env, DIRECTION, face);
                    assert!(env.is_same_object(&answer, &expected).unwrap(), "{face}");
                    // Refused after `next` too, and the cursor stays.
                    assert_eq!(remove(env, &walked).unwrap_err(), UNSUPPORTED);
                }
                for _ in 0..2 {
                    assert!(!has_next(env, &walked)?);
                    assert_eq!(next(env, &walked).unwrap_err(), EXHAUSTED);
                }
                let first = next(env, &untouched)?;
                let expected = constant(env, DIRECTION, faces[0]);
                assert!(env.is_same_object(&first, &expected).unwrap());
            }
            assert_eq!(count(), 0);
            // One call per `iterator()`. The walk itself never enters the bridge.
            assert_eq!(with(|s| s.backend.host_calls), calls + 4);

            let plane = constant(env, PLANE, "HORIZONTAL");
            let hooked = || {
                let rows = [("demo/PlaneEdit".to_owned(), [PLANE.to_owned()].into())].into();
                GameMixins::Selected(Selection::build(&rows, vec![], &|_| None).into())
            };
            let clean = LaunchMixinDecisions::default;
            let edit = LaunchMixinDecisions::parse(&[format!("demo/PlaneEdit\t1\t{PLANE}")])?;
            let index: usize = std::env::var("DECAF_BLOCK_ENUM_CHILD")
                .unwrap()
                .parse()
                .unwrap();
            let (case, decisions, selection, exact) = [
                ("pending", clean(), GameMixins::Pending, false),
                ("plane unknown", clean(), incomplete(PLANE), false),
                ("direction unknown", clean(), incomplete(DIRECTION), false),
                ("plane mixed", edit, hooked(), false),
                ("other class unknown", clean(), incomplete(ARMOR), true),
                (
                    "none",
                    clean(),
                    GameMixins::Selected(Default::default()),
                    true,
                ),
            ]
            .into_iter()
            .nth(index)
            .unwrap();
            with(|s| {
                let host = s.backend.host();
                host.set_launch_mixin_decisions(decisions);
                host.install_game_mixins(selection);
                assert_eq!(
                    host.direction_plane_faces("HORIZONTAL").is_some(),
                    exact,
                    "{case}"
                );
            });
            let before = count();
            let answer = iterator(env, &plane);
            if exact {
                let answer = answer?;
                assert!(env.is_instance_of(&answer, GUAVA).unwrap(), "{case}");
                assert_eq!(count(), before, "{case}");
            } else {
                // Refuse either the counted receiver or use of a counted iterator.
                let error = answer
                    .and_then(|unknown| has_next(env, &unknown))
                    .unwrap_err();
                assert!(
                    error.contains("Direction$Plane#iterator()"),
                    "{case}: {error}"
                );
                assert_eq!(count(), before + 1, "{case} {error}");
            }
            // Only ask about another member while the receiver is known.
            if exact {
                let before = count();
                if env
                    .call_method(&plane, "stream", "()Ljava/util/stream/Stream;", &[])
                    .is_err()
                {
                    crate::java_error(env);
                }
                assert!(count() > before);
            }
            Ok(())
        });
    }
}

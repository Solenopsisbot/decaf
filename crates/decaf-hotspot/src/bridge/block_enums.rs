//! 26.3 methods whose operands and results are already JVM constants.
//! Match the live parent field, so a name in another loader cannot qualify.
use super::*;

const VARIANT: &str = "net/minecraft/data/BlockFamily$Variant";
const ARMOR: &str = "net/minecraft/world/item/equipment/ArmorType";
const DYE: &str = "net/minecraft/world/item/DyeColor";
const SLOT: &str = "net/minecraft/world/entity/EquipmentSlot";
const GROUP: &str = "net/minecraft/world/entity/EquipmentSlotGroup";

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

    pub(super) fn block_enum_answer<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        route: &Route,
        recv: &JObject,
        args: Option<&JObjectArray>,
    ) -> Result<Option<JObject<'l>>, Fail> {
        let r = &route.member;
        if !matches!(r.owner.as_str(), VARIANT | GROUP | ARMOR | DYE)
            || !self.facts.pinned_fabric_surface()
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
    use horizon_native_java::{GameMixins, Selection};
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

    /// Every constant's three text getters on the pinned shims, then the Mixin
    /// selections that may change them, and a getter nothing here answers.
    #[test]
    fn dye_text_is_the_constants_own_literal() {
        let (Ok(shims), Ok(cp)) = (
            std::env::var("DECAF_MODMETA_SHIMS"),
            std::env::var("DECAF_FABRIC_CP"),
        ) else {
            assert!(std::env::var_os("DECAF_REQUIRE_MODMETA").is_none());
            eprintln!("skipped: needs the production Fabric shims and runtime");
            return;
        };
        // A process holds one HotSpot VM.
        if std::env::var_os("DECAF_DYE_TEXT_CHILD").is_none() {
            let name = format!(
                "{}::dye_text_is_the_constants_own_literal",
                module_path!().split_once("::").unwrap().1
            );
            let output = Command::new(std::env::current_exe().unwrap())
                .args(["--exact", &name, "--nocapture"])
                .env("DECAF_DYE_TEXT_CHILD", "1")
                .output()
                .unwrap();
            let stdout = String::from_utf8_lossy(&output.stdout);
            assert!(
                output.status.success() && stdout.contains("1 passed"),
                "{stdout}\n{}",
                String::from_utf8_lossy(&output.stderr)
            );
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

            let incomplete = |class: &str| {
                let mut selection = Selection::default();
                selection.mark_incomplete(&[class.to_owned()].into());
                GameMixins::Selected(selection.into())
            };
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
        attachment.detach().unwrap();
        // SAFETY: the only attachment is gone.
        unsafe { vm.destroy() }.unwrap();
        result.unwrap();
    }
}

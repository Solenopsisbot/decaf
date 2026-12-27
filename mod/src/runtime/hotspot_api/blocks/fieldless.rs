//! Vanilla interfaces a `getstatic` may be resolved past. The JVM looks in a
//! class's superinterfaces before its superclass (JVMS 5.4.3.2), so a mod's
//! read of an inherited `HALF` reaches `DoublePlantBlock` only if none of
//! its interfaces declares one.
use super::*;

const ENTITY_BLOCK: &str = "net/minecraft/world/level/block/EntityBlock";

/// (interface, its superinterfaces). javap -p 26.3: none of them declares a
/// field or a `<clinit>`, and the superinterfaces listed are all there are.
const INTERFACES: &[(&str, &[&str])] = &[
    (ENTITY_BLOCK, &[]),
    (
        bases::WATERLOGGABLE,
        &[bases::BUCKET_PICKUP, bases::LIQUID_CONTAINER],
    ),
    (bases::BUCKET_PICKUP, &[]),
    (bases::LIQUID_CONTAINER, &[]),
    (bases::BONEMEALABLE, &[]),
];

/// Whether field resolution passes `name` and its superinterfaces as pinned:
/// Fabric's game classes, and none of them replaced by a jar or mixed.
/// `None` for an interface not pinned here.
pub(super) fn passes(host: &StdHost, mixed: Mixed<'_>, name: &str) -> Option<bool> {
    let (name, parents) = INTERFACES.iter().find(|(row, _)| *row == name)?;
    Some(
        !host.is_neoforge_game_classes()
            && std::iter::once(name)
                .chain(*parents)
                .all(|&class| !host.linked_classes.contains_key(class) && !mixed(class)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verified_block_fieldless_interfaces_list_their_whole_ancestry() {
        for (name, parents) in INTERFACES {
            for parent in *parents {
                let row = INTERFACES.iter().find(|(row, _)| row == parent);
                assert!(row.is_some_and(|(_, above)| above.is_empty()), "{name}");
            }
            assert_eq!(passes(&StdHost::new(), &|_: &str| false, name), Some(true));
            for class in std::iter::once(name).chain(*parents) {
                let mixed = |c: &str| c == *class;
                assert_eq!(passes(&StdHost::new(), &mixed, name), Some(false));
            }
            let mut neoforge = StdHost::new();
            neoforge.neoforge_game_classes = Some(true);
            assert_eq!(passes(&neoforge, &|_: &str| false, name), Some(false));
        }
        let other = "net/minecraft/world/level/block/Fallable";
        assert_eq!(passes(&StdHost::new(), &|_: &str| false, other), None);
    }

    /// Farmer's Delight's WildRiceBlock, from javac's own bytecode: `HALF` is
    /// read through the block's own class, past its two interfaces.
    #[test]
    fn verified_block_double_plant_half_is_read_past_fieldless_interfaces() {
        let Some(classes) = crate::runtime::mixin_handlers::testing::javac(
            "double-plant",
            &[
                (
                    "net/minecraft/world/level/block/state/properties/Property.java",
                    "package net.minecraft.world.level.block.state.properties; public class Property {}",
                ),
                (
                    "net/minecraft/world/level/block/state/properties/BooleanProperty.java",
                    "package net.minecraft.world.level.block.state.properties; public class BooleanProperty extends Property {}",
                ),
                (
                    "net/minecraft/world/level/block/state/properties/EnumProperty.java",
                    "package net.minecraft.world.level.block.state.properties; public class EnumProperty extends Property {}",
                ),
                (
                    "net/minecraft/world/level/block/state/StateDefinition.java",
                    "package net.minecraft.world.level.block.state; import net.minecraft.world.level.block.state.properties.Property;\n\
                     public class StateDefinition { public static class Builder { public Builder add(Property... p) { return this; } } }",
                ),
                (
                    "net/minecraft/world/level/block/DoublePlantBlock.java",
                    "package net.minecraft.world.level.block; import net.minecraft.world.level.block.state.StateDefinition;\n\
                     public class DoublePlantBlock {\n\
                       public static final net.minecraft.world.level.block.state.properties.EnumProperty HALF = null;\n\
                       protected void createBlockStateDefinition(StateDefinition.Builder b) {} }",
                ),
                (
                    "net/minecraft/world/level/block/BucketPickup.java",
                    "package net.minecraft.world.level.block; public interface BucketPickup {}",
                ),
                (
                    "net/minecraft/world/level/block/LiquidBlockContainer.java",
                    "package net.minecraft.world.level.block; public interface LiquidBlockContainer {}",
                ),
                (
                    "net/minecraft/world/level/block/SimpleWaterloggedBlock.java",
                    "package net.minecraft.world.level.block; public interface SimpleWaterloggedBlock extends BucketPickup, LiquidBlockContainer {}",
                ),
                (
                    "net/minecraft/world/level/block/BonemealableBlock.java",
                    "package net.minecraft.world.level.block; public interface BonemealableBlock {}",
                ),
                (
                    "net/minecraft/world/level/block/Fallable.java",
                    "package net.minecraft.world.level.block; public interface Fallable {}",
                ),
                (
                    "demo/Cases.java",
                    "package demo; import net.minecraft.world.level.block.*;\n\
                     import net.minecraft.world.level.block.state.StateDefinition;\n\
                     import net.minecraft.world.level.block.state.properties.*;\n\
                     public class Cases {\n\
                       public static class Rice extends DoublePlantBlock implements SimpleWaterloggedBlock, BonemealableBlock {\n\
                         public static final BooleanProperty WATERLOGGED = null;\n\
                         protected void createBlockStateDefinition(StateDefinition.Builder b) { b.add(HALF, WATERLOGGED); } }\n\
                       public static class Reed extends DoublePlantBlock implements SimpleWaterloggedBlock {\n\
                         public static final BooleanProperty WATERLOGGED = null;\n\
                         protected void createBlockStateDefinition(StateDefinition.Builder b) { super.createBlockStateDefinition(b); b.add(WATERLOGGED); } }\n\
                       public static class Falls extends DoublePlantBlock implements Fallable {\n\
                         protected void createBlockStateDefinition(StateDefinition.Builder b) { b.add(HALF); } }\n\
                     }",
                ),
            ],
        ) else {
            return;
        };
        let host = StdHost::new();
        let discover = |name: &str, mixed: Mixed<'_>| {
            let file = ClassFile::parse(&classes[&format!("demo/Cases${name}")]).unwrap();
            let method = file
                .methods
                .iter()
                .find(|m| m.name == "createBlockStateDefinition" && m.descriptor == OVERRIDE)
                .unwrap();
            declaration_fields(&host, mixed, &[&file], 0, method)
        };
        let half = Value::Host(HostRef::new(
            HostKind::BlockStateProperty,
            "DOUBLE_BLOCK_HALF",
        ));
        for name in ["Rice", "Reed"] {
            let fields = discover(name, &|_: &str| false).unwrap();
            let [
                PropertySource::Captured(first),
                PropertySource::Static { depth: 0, field },
            ] = fields.as_slice()
            else {
                panic!("{name}")
            };
            assert_eq!(
                (first, field.name.as_str()),
                (&half, "WATERLOGGED"),
                "{name}"
            );
            for class in [bases::DOUBLE_PLANT, PROPERTIES] {
                assert!(
                    discover(name, &|c: &str| c == class).is_none(),
                    "{name} {class}"
                );
            }
        }
        for class in [
            bases::WATERLOGGABLE,
            bases::BUCKET_PICKUP,
            bases::LIQUID_CONTAINER,
            bases::BONEMEALABLE,
        ] {
            assert!(discover("Rice", &|c: &str| c == class).is_none(), "{class}");
        }
        // The super call reads DoublePlantBlock's own `HALF`: no interface
        // of the mod class is on that path.
        assert!(discover("Reed", &|c: &str| c == bases::WATERLOGGABLE).is_some());
        // A vanilla interface nobody read stays a refusal.
        assert!(discover("Falls", &|_: &str| false).is_none());
    }
}

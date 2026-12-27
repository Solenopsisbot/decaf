//! `super.createBlockStateDefinition(builder)` in a mod's override, before
//! or after its own `builder.add(...)`. The order adds nothing to the proof:
//! StateDefinition's constructor sorts the properties by name (26.3 javap:
//! `ImmutableSortedMap.copyOf`), and a repeated name throws in either order,
//! which [`BlockDeclaration::finish`] refuses.
use super::*;

/// The properties the call adds. `code` starts at its `invokespecial`, past
/// `aload_0; aload_1`, and is left after it.
pub(super) fn read(
    host: &StdHost,
    mixed: Mixed<'_>,
    classes: &[&ClassFile],
    depth: usize,
    code: &mut &[u8],
) -> Option<Vec<PropertySource>> {
    let class = *classes.get(depth)?;
    let call = &class.method_site(index(code, 0xb7)?).ok()?.method;
    if call.owner != class.super_name
        || call.name != "createBlockStateDefinition"
        || call.descriptor != OVERRIDE
    {
        return None;
    }
    if let Some(parent) = classes.get(depth + 1) {
        // Resolve the invokespecial against the immediate superclass.
        // Recheck its entire body and resolve its own field owners.
        if parent.name != call.owner {
            return None;
        }
        let inherited = parent
            .methods
            .iter()
            .find(|m| m.name == call.name && m.descriptor == OVERRIDE)?;
        return declaration_fields(host, mixed, classes, depth + 1, inherited);
    }
    if call.owner == TURTLE_EGG {
        return inherited_eggs(host, mixed);
    }
    if let Some(base) = bases::base(&call.owner).filter(|base| !base.properties.is_empty()) {
        // The immediate vanilla super declares exactly these (javap).
        return bases::fields(host, mixed, base);
    }
    // The captured 26.3 declaring-class table distinguishes a direct
    // vanilla super inheriting Block's bare return from a real addition.
    (vanilla_block_state_definers::is_block_class(&call.owner)
        && !vanilla_block_state_definers::adds_properties(&call.owner))
    .then(Vec::new)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// javac's own bytecode for a super call on either side of `add`, and
    /// for a fence-like block naming CrossCollisionBlock's statics.
    #[test]
    fn verified_block_super_definition_reads_either_order() {
        let Some(classes) = crate::runtime::mixin_handlers::testing::javac(
            "super-definition",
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
                    "net/minecraft/world/level/block/state/StateDefinition.java",
                    "package net.minecraft.world.level.block.state; import net.minecraft.world.level.block.state.properties.Property;\n\
                     public class StateDefinition { public static class Builder { public Builder add(Property... p) { return this; } } }",
                ),
                (
                    "net/minecraft/world/level/block/Block.java",
                    "package net.minecraft.world.level.block; import net.minecraft.world.level.block.state.StateDefinition;\n\
                     public class Block { protected void createBlockStateDefinition(StateDefinition.Builder b) {} }",
                ),
                (
                    "net/minecraft/world/level/block/SlabBlock.java",
                    "package net.minecraft.world.level.block; public class SlabBlock extends Block {}",
                ),
                (
                    "net/minecraft/world/level/block/WallBlock.java",
                    "package net.minecraft.world.level.block; public class WallBlock extends Block {}",
                ),
                (
                    "net/minecraft/world/level/block/CropBlock.java",
                    "package net.minecraft.world.level.block; public class CropBlock extends Block {}",
                ),
                (
                    "net/minecraft/world/level/block/TurtleEggBlock.java",
                    "package net.minecraft.world.level.block; public class TurtleEggBlock extends Block {\n\
                       protected void createBlockStateDefinition(net.minecraft.world.level.block.state.StateDefinition.Builder b) {} }",
                ),
                (
                    "net/minecraft/world/level/block/CrossCollisionBlock.java",
                    "package net.minecraft.world.level.block; import net.minecraft.world.level.block.state.properties.BooleanProperty;\n\
                     public class CrossCollisionBlock extends Block {\n\
                       public static final BooleanProperty NORTH = null, EAST = null, SOUTH = null, WEST = null, WATERLOGGED = null;\n\
                       protected Object makeShapes(float a) { return null; } }",
                ),
                (
                    "demo/Cases.java",
                    "package demo; import net.minecraft.world.level.block.*;\n\
                     import net.minecraft.world.level.block.state.StateDefinition;\n\
                     import net.minecraft.world.level.block.state.properties.*;\n\
                     public class Cases {\n\
                       public static class Before extends Block {\n\
                         public static final BooleanProperty A = null;\n\
                         protected void createBlockStateDefinition(StateDefinition.Builder b) { super.createBlockStateDefinition(b); b.add(A); } }\n\
                       public static class After extends Block {\n\
                         public static final BooleanProperty A = null;\n\
                         protected void createBlockStateDefinition(StateDefinition.Builder b) { b.add(A); super.createBlockStateDefinition(b); } }\n\
                       public static class Child extends After {\n\
                         public static final BooleanProperty B = null;\n\
                         protected void createBlockStateDefinition(StateDefinition.Builder b) { b.add(B); super.createBlockStateDefinition(b); } }\n\
                       public static class Twice extends Block {\n\
                         public static final BooleanProperty A = null;\n\
                         protected void createBlockStateDefinition(StateDefinition.Builder b) { super.createBlockStateDefinition(b); b.add(A); super.createBlockStateDefinition(b); } }\n\
                       public static class More extends Block {\n\
                         public static final BooleanProperty A = null, B = null;\n\
                         protected void createBlockStateDefinition(StateDefinition.Builder b) { b.add(A); super.createBlockStateDefinition(b); b.add(B); } }\n\
                       public static class Slab extends SlabBlock {\n\
                         public static final BooleanProperty A = null;\n\
                         protected void createBlockStateDefinition(StateDefinition.Builder b) { b.add(A); super.createBlockStateDefinition(b); } }\n\
                       public static class Wall extends WallBlock {\n\
                         public static final BooleanProperty A = null;\n\
                         protected void createBlockStateDefinition(StateDefinition.Builder b) { b.add(A); super.createBlockStateDefinition(b); } }\n\
                       public static class Crop extends CropBlock {\n\
                         public static final BooleanProperty A = null;\n\
                         protected void createBlockStateDefinition(StateDefinition.Builder b) { b.add(A); super.createBlockStateDefinition(b); } }\n\
                       public static class Egg extends TurtleEggBlock {\n\
                         public static final BooleanProperty A = null;\n\
                         protected void createBlockStateDefinition(StateDefinition.Builder b) { super.createBlockStateDefinition(b); b.add(A); } }\n\
                       public static class Rail extends CrossCollisionBlock {\n\
                         protected void createBlockStateDefinition(StateDefinition.Builder b) { b.add(NORTH, EAST, WEST, SOUTH, WATERLOGGED); } }\n\
                       public static class Shaped extends Rail {\n\
                         protected Object makeShapes(float a) { return this; } }\n\
                     }",
                ),
            ],
        ) else {
            return;
        };
        let case = |name: &str| ClassFile::parse(&classes[&format!("demo/Cases${name}")]).unwrap();
        let host = StdHost::new();
        let discover = |chain: &[&str], mixed: Mixed<'_>| {
            let files: Vec<_> = chain.iter().map(|name| case(name)).collect();
            let files: Vec<_> = files.iter().collect();
            let method = files[0]
                .methods
                .iter()
                .find(|m| m.name == "createBlockStateDefinition" && m.descriptor == OVERRIDE)
                .unwrap();
            declaration_fields(&host, mixed, &files, 0, method)
        };
        let unmixed = |_: &str| false;
        for (chain, expected) in [
            (&["Before"][..], &[(0, "A")][..]),
            (&["After"][..], &[(0, "A")][..]),
            (&["Child", "After"][..], &[(0, "B"), (1, "A")][..]),
        ] {
            let found = discover(chain, &unmixed).unwrap();
            let found: Vec<_> = found
                .iter()
                .map(|source| match source {
                    PropertySource::Static { depth, field } => (*depth, field.name.as_str()),
                    _ => panic!("not a mod static"),
                })
                .collect();
            assert_eq!(found, expected, "{chain:?}");
        }
        for name in ["Twice", "More", "Crop"] {
            assert!(discover(&[name], &unmixed).is_none(), "{name}");
        }

        // SlabBlock's two and WallBlock's six are pinned (`bases`), whatever the order.
        for (name, base, expected) in [
            ("Slab", bases::SLAB, &["A", "SLAB_TYPE", "WATERLOGGED"][..]),
            (
                "Wall",
                bases::WALL,
                &[
                    "A",
                    "UP",
                    "NORTH_WALL",
                    "EAST_WALL",
                    "WEST_WALL",
                    "SOUTH_WALL",
                    "WATERLOGGED",
                ][..],
            ),
        ] {
            let found = discover(&[name], &unmixed).unwrap();
            let names: Vec<_> = found
                .iter()
                .map(|source| match source {
                    PropertySource::Captured(Value::Host(property)) => property.key(),
                    PropertySource::Static { field, .. } => field.name.as_str(),
                    _ => panic!("neither captured nor a mod static"),
                })
                .collect();
            assert_eq!(names, expected);
            for class in [base, PROPERTIES] {
                assert!(
                    discover(&[name], &|c: &str| c == class).is_none(),
                    "{name} {class}"
                );
            }
        }

        // Naturalist's TortoiseEggBlock: TurtleEggBlock's two, then its own.
        let egg = discover(&["Egg"], &unmixed).unwrap();
        let names: Vec<_> = egg
            .iter()
            .map(|source| match source {
                PropertySource::Captured(Value::Host(property)) => property.key(),
                PropertySource::Static { field, .. } => field.name.as_str(),
                _ => panic!("neither captured nor a mod static"),
            })
            .collect();
        assert_eq!(names, ["HATCH", "EGGS", "A"]);
        for class in [TURTLE_EGG, PROPERTIES] {
            assert!(
                discover(&["Egg"], &|c: &str| c == class).is_none(),
                "{class}"
            );
        }

        let rail = discover(&["Rail"], &unmixed).unwrap();
        let names: Vec<_> = rail
            .iter()
            .map(|source| match source {
                PropertySource::Captured(Value::Host(property)) => property.key(),
                _ => panic!("not captured"),
            })
            .collect();
        assert_eq!(names, ["NORTH", "EAST", "WEST", "SOUTH", "WATERLOGGED"]);
        for class in [cross_collision::CLASS, bases::PIPE, PROPERTIES] {
            assert!(
                discover(&["Rail"], &|c: &str| c == class).is_none(),
                "{class}"
            );
        }
        let (rail, shaped) = (case("Rail"), case("Shaped"));
        assert!(cross_collision::shapes_inherited(&[&rail]));
        assert!(!cross_collision::shapes_inherited(&[&shaped, &rail]));
    }
}

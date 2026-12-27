//! `CrossCollisionBlock(float x5, Properties)`, the base of a mod's own
//! fence-like block. javap of the 26.3 classes: `<init>` 0..3 calls
//! `Block.<init>`, whose registered default is `any()`, then 6..32 stores
//! two `makeShapes` results. It registers no other default and declares no
//! `createBlockStateDefinition`. The constructor itself stays counted.
use super::*;

pub(super) const CLASS: &str = "net/minecraft/world/level/block/CrossCollisionBlock";
pub(super) const CTOR: &str =
    "(FFFFFLnet/minecraft/world/level/block/state/BlockBehaviour$Properties;)V";

/// `makeShapes` reads these from every state: `lambda$makeShapes$0` 2..53 the
/// four of PROPERTY_BY_DIRECTION (the horizontal entries of PipeBlock's map),
/// and `Block.getShapeForEachState` WATERLOGGED, through
/// `lambda$getShapeForEachState$3` 0..10. `getValue` throws for a missing one.
const FIELDS: [&str; 5] = ["NORTH", "EAST", "SOUTH", "WEST", "WATERLOGGED"];

/// Whether the constructor's shape maps can be built from this definition.
pub(super) fn complete(rows: &BTreeMap<String, StatePropertyInfo>) -> bool {
    FIELDS
        .iter()
        .all(|field| rows.values().any(|info| info.field == *field))
}

/// The constructor calls `makeShapes`, and that `getShapeForEachState`,
/// virtually on the object under construction. Both are protected and not
/// final: a mod's override could register another default there.
pub(super) fn shapes_inherited(classes: &[&ClassFile]) -> bool {
    !classes
        .iter()
        .flat_map(|class| &class.methods)
        .any(|m| matches!(&*m.name, "makeShapes" | "getShapeForEachState"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn property(field: &str) -> Value {
        Value::Host(HostRef::new(HostKind::BlockStateProperty, field))
    }

    fn finish(host: &mut StdHost, fields: &[&str]) -> bool {
        let values: Vec<_> = fields.iter().map(|field| property(field)).collect();
        BlockDeclaration {
            owner: HostRef::new(HostKind::JarObject, "sample/Rail#01"),
            vanilla_base: CLASS.to_owned(),
            inherits_getter: true,
            register_hook: false,
            conditional_property: None,
            guarded_unknown: false,
            fields: values
                .iter()
                .cloned()
                .map(PropertySource::Captured)
                .collect(),
        }
        .finish(host, &values)
    }

    #[test]
    fn verified_block_cross_collision_constructor_is_exact() {
        let other = Value::Ref(Some("other/0".into()));
        let ctor = |owner: &str, descriptor: &str| MethodRef {
            owner: owner.into(),
            name: "<init>".into(),
            descriptor: descriptor.into(),
        };
        let args = vec![other; 6];
        assert!(declaration_constructor(&ctor(CLASS, CTOR), &args));
        assert!(!declaration_constructor(&ctor(CLASS, CTOR), &args[..5]));
        assert!(!declaration_constructor(&ctor(FENCE, CTOR), &args));
        assert_eq!(properties_argument(&ctor(CLASS, CTOR)), 5);
        // Block.<init> 61 is the only registerDefaultState in the chain.
        assert_eq!(bases::base(CLASS).unwrap().registers, 1);
    }

    #[test]
    fn verified_block_cross_collision_needs_its_shape_inputs() {
        for missing in 0..FIELDS.len() {
            let mut partial = FIELDS.to_vec();
            partial.remove(missing);
            assert!(!finish(&mut StdHost::new(), &partial), "{missing}");
        }
        assert!(!finish(&mut StdHost::new(), &[]));
        // WallBlock's NORTH is another property of the same name.
        let wall = ["NORTH_WALL", "EAST", "SOUTH", "WEST", "WATERLOGGED"];
        assert!(!finish(&mut StdHost::new(), &wall));

        let mut host = StdHost::new();
        assert!(finish(&mut host, &FIELDS));
        let block = Value::Host(host.jvm_block_owners["sample/Rail#01"].block.clone());
        let get = MethodRef {
            owner: CLASS.into(),
            name: "defaultBlockState".into(),
            descriptor: "()Lnet/minecraft/world/level/block/state/BlockState;".into(),
        };
        let default = host.jvm_block_call(&get, &block, &[]).unwrap().unwrap();
        let Value::Host(state) = &default else {
            panic!()
        };
        // Block.<init>'s any(): every boolean at its first value, true.
        assert!(
            host.block_states[state.key()]
                .1
                .values()
                .all(|v| v == "true")
        );
        let (_, definition, states) = host.jvm_block_graph(state).unwrap();
        assert_eq!(states.len(), 32);
        let any = MethodRef {
            owner: DEFINITION.into(),
            name: "any".into(),
            descriptor: ANY.into(),
        };
        let any = host.jvm_block_call(&any, &definition, &[]).unwrap();
        assert_eq!(any, Some(default));
    }
}

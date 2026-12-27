//! Which calls of `PoiTypes.getBlockStates(Block)` the bridge may answer.
//!
//! 26.3 (`javap -c -p` of the client jar) runs exactly
//! `ImmutableSet.copyOf(block.getStateDefinition().getPossibleStates())`. It is a private static
//! method, which a mod reaches through its access widener (VillagersPlus), and it reads no field
//! of `PoiTypes`. So the answer is known when three things are:
//!
//! * the operand is a block whose complete definition was verified at construction. A selected
//!   Mixin on `getStateDefinition`, `getPossibleStates` or anything the states are built by
//!   leaves the block without one (`hooks.rs`);
//! * its class inherits `Block.getStateDefinition`. An override is the mod's own code, which the
//!   game runs here;
//! * no selected Mixin on `PoiTypes` can change the method.
//!
//! The host has no Java object for the set. It names the definition, and the bridge
//! (`decaf-hotspot`, `bridge/poi_types.rs`) copies that definition's one list.
//!
//! # Lithium
//!
//! `game_method_exact` refuses every method of a class whose Mixin has a static initializer the
//! walk cannot bound, as Lithium 0.26.5's `PoiTypesMixin` has: it makes a fastutil map. That
//! class was read whole: an empty constructor and
//! `TYPE_BY_STATE = new Reference2ReferenceOpenHashMap(TYPE_BY_STATE)`. The initializer stores a
//! field `getBlockStates` never reads, and passes nothing else on. It is let past here only, by
//! the SHA-256 of the class file the launch gives real Mixin, and only while its config plugin
//! provably edits no class. It proves nothing about the map or the methods that use it.
use super::*;

const POI_TYPES: &str = "net/minecraft/world/entity/ai/village/poi/PoiTypes";
const GET_BLOCK_STATES: &str = "(Lnet/minecraft/world/level/block/Block;)Ljava/util/Set;";
const LITHIUM: &str =
    "net/caffeinemc/mods/lithium/fabric/mixin/collections/poi_types/PoiTypesMixin";
/// `lithium-fabric-0.26.5+mc26.3.jar`.
const LITHIUM_SHA256: [u8; 32] = [
    0x4d, 0x98, 0x9e, 0xd6, 0xa7, 0xa6, 0xc6, 0xf5, 0xa2, 0x9e, 0x97, 0x60, 0x0a, 0x15, 0x63, 0x94,
    0x6e, 0xa4, 0xa0, 0xdd, 0x2f, 0x03, 0x74, 0xb6, 0x7f, 0xa1, 0xb1, 0xde, 0x39, 0x8e, 0x08, 0xa1,
];

impl StdHost {
    /// The definition whose `getPossibleStates()` the exact call `r` copies, when all of the
    /// module docs hold. `None` for every other call: it keeps its count.
    pub fn jvm_poi_block_states(&self, r: &MethodRef, args: &[Value]) -> Option<Value> {
        if (r.owner.as_str(), r.name.as_str(), r.descriptor.as_str())
            != (POI_TYPES, "getBlockStates", GET_BLOCK_STATES)
        {
            return None;
        }
        let [Value::Host(block)] = args else {
            return None;
        };
        let owner = java_block(block)?;
        let entry = self.jvm_block_owners.get(owner)?;
        if !entry.inherits_getter || entry.block.origin() != block.origin() {
            return None;
        }
        let definition = HostRef::for_block(HostKind::JvmBlockDefinition, owner, &entry.block);
        // Also whether the definition is known, and within the bound a caller may walk.
        self.jvm_state_count(&definition)?;
        self.game_method_exact_beside(POI_TYPES, "getBlockStates", GET_BLOCK_STATES, &|mixin| {
            mixin == LITHIUM
                && self.launch_mixin_is(LITHIUM, &LITHIUM_SHA256)
                && self.mixin_plugin_edits_harmless(LITHIUM)
        })
        .then_some(Value::Host(definition))
    }
}

#[cfg(test)]
mod tests {
    use super::super::selected::{LaunchClasses, MixinInterfaces};
    use super::*;
    use crate::runtime::game_mixin_gate::Selection;
    use crate::runtime::mixin_handlers::testing::javac;
    use crate::runtime::{ClassFile, GameMixins};
    use std::collections::BTreeSet;

    const OWNER: &str = "demo/Table#01";

    fn call() -> MethodRef {
        MethodRef {
            owner: POI_TYPES.into(),
            name: "getBlockStates".into(),
            descriptor: GET_BLOCK_STATES.into(),
        }
    }

    /// A host with one verified block of `fields`, and that block.
    fn table(fields: &[&str], inherits_getter: bool) -> (StdHost, Value) {
        let property = |field: &str| Value::Host(HostRef::new(HostKind::BlockStateProperty, field));
        let values: Vec<_> = fields.iter().map(|field| property(field)).collect();
        let mut host = StdHost::new();
        let plan = BlockDeclaration {
            owner: HostRef::new(HostKind::JarObject, OWNER),
            vanilla_base: ENTITY_BASE.to_owned(),
            inherits_getter,
            register_hook: false,
            conditional_property: None,
            guarded_unknown: false,
            fields: values
                .iter()
                .cloned()
                .map(PropertySource::Captured)
                .collect(),
        };
        assert!(plan.finish(&mut host, &values));
        let block = Value::Host(host.jvm_block_owners[OWNER].block.clone());
        (host, block)
    }

    #[test]
    fn verified_block_poi_states_name_the_blocks_own_definition() {
        for (fields, size) in [
            (&["LIT"][..], 2),
            (&["ROTATION_16", "LIT", "HORIZONTAL_FACING"][..], 128),
            (&["ROTATION_16", "LIT", "FACING_HOPPER"][..], 160),
        ] {
            let (mut host, block) = table(fields, true);
            let args = std::slice::from_ref(&block);
            let minted = host.block_states.len();
            let answer = host.jvm_poi_block_states(&call(), args).unwrap();
            // Recognising the call mints no state.
            assert_eq!(host.block_states.len(), minted);
            let getter = MethodRef {
                owner: BLOCK_CLASS.into(),
                name: "getStateDefinition".into(),
                descriptor: GET_DEFINITION.into(),
            };
            assert_eq!(
                host.jvm_block_call(&getter, &block, &[]).unwrap(),
                Some(answer.clone())
            );
            let Value::Host(definition) = &answer else {
                panic!("typed definition")
            };
            assert_eq!(host.jvm_state_count(definition), Some(size));
            // A default the host does not know changes no possible state.
            host.forget_default(&block);
            assert_eq!(host.jvm_poi_block_states(&call(), args), Some(answer));
            assert_eq!(host.unknown_host_call_count(), 0);
        }
    }

    #[test]
    fn verified_block_poi_states_refuse_every_other_call() {
        let (mut host, block) = table(&["LIT"], true);
        let args = std::slice::from_ref(&block);
        for (owner, name, descriptor) in [
            (POI_TYPES, "register", GET_BLOCK_STATES),
            (
                POI_TYPES,
                "getBlockStates",
                "(Lnet/minecraft/world/level/block/Block;)Lcom/google/common/collect/ImmutableSet;",
            ),
            (
                "net/minecraft/world/entity/ai/village/poi/PoiType",
                "getBlockStates",
                GET_BLOCK_STATES,
            ),
        ] {
            let wrong = MethodRef {
                owner: owner.into(),
                name: name.into(),
                descriptor: descriptor.into(),
            };
            assert!(host.jvm_poi_block_states(&wrong, args).is_none(), "{name}");
        }
        let stone = crate::runtime::game_object::server_value("game/block/minecraft:stone".into());
        // The same marker from another construction.
        let forged = Value::Host(HostRef::new(HostKind::JarObject, OWNER));
        for other in [
            Value::Ref(None),
            Value::Ref(Some(OWNER.into())),
            stone,
            forged,
        ] {
            assert!(host.jvm_poi_block_states(&call(), &[other]).is_none());
        }
        assert!(host.jvm_poi_block_states(&call(), &[]).is_none());
        assert!(
            host.jvm_poi_block_states(&call(), &[block.clone(), block.clone()])
                .is_none()
        );
        host.unknown_block_state_definitions.insert(OWNER.into());
        assert!(host.jvm_poi_block_states(&call(), args).is_none());

        let (host, block) = table(&["LIT"], false);
        assert!(host.jvm_poi_block_states(&call(), &[block]).is_none());
    }

    #[test]
    fn verified_block_poi_states_follow_the_selected_mixins() {
        const HEAD: &str = "import org.spongepowered.asm.mixin.*;\n\
             import org.spongepowered.asm.mixin.injection.*;\n\
             import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;\n\
             @Mixin(targets = \"net.minecraft.world.entity.ai.village.poi.PoiTypes\")\n";
        let handler = |class: &str, method: &str| {
            format!(
                "package demo; {HEAD} public class {class} {{\n\
                   @Inject(method = \"{method}\", at = @At(\"RETURN\"), cancellable = true)\n\
                   private static void h(CallbackInfo ci) {{}}\n\
                 }}"
            )
        };
        let lithium = format!(
            "package net.caffeinemc.mods.lithium.fabric.mixin.collections.poi_types; {HEAD}\
             public class PoiTypesMixin {{\n\
               @Shadow @Mutable private static java.util.Map<Object, Object> TYPE_BY_STATE;\n\
               static {{ TYPE_BY_STATE = new demo.FastMap(TYPE_BY_STATE); }}\n\
             }}"
        );
        let Some(classes) = javac(
            "poi-states",
            &[
                (
                    "demo/States.java",
                    handler("States", "getBlockStates").as_str(),
                ),
                ("demo/HasPoi.java", handler("HasPoi", "hasPoi").as_str()),
                (
                    "demo/FastMap.java",
                    "package demo; public class FastMap extends java.util.HashMap<Object, Object> { public FastMap(java.util.Map<Object, Object> m) { super(m); } }",
                ),
                (format!("{LITHIUM}.java").as_str(), lithium.as_str()),
            ],
        ) else {
            return;
        };
        let classes: BTreeMap<String, ClassFile> = classes
            .into_iter()
            .map(|(name, bytes)| (name, ClassFile::parse(&bytes).unwrap()))
            .collect();
        let (mut host, block) = table(&["LIT"], true);
        // `digest`: what the launch says Lithium's class file is. `idle`: its plugin edits nothing.
        let mut answered = |mixins: &[&str], digest: Option<[u8; 32]>, idle: bool| {
            let rows: BTreeMap<String, BTreeSet<String>> = mixins
                .iter()
                .map(|mixin| ((*mixin).to_owned(), [POI_TYPES.to_owned()].into()))
                .collect();
            let mut selection = Selection::build(&rows, vec![], &|name| classes.get(name));
            let mut launch = LaunchClasses::default();
            if let Some(digest) = digest {
                let edges = MixinInterfaces {
                    is_interface: false,
                    accessor: false,
                    declared: vec![],
                    soft: vec![],
                };
                launch.mixins.insert(LITHIUM.to_owned(), (digest, edges));
            }
            selection.launch_classes = Some(launch);
            if idle {
                selection.graph.harmless.insert(LITHIUM.to_owned());
            }
            host.install_game_mixins(GameMixins::Selected(selection.into()));
            host.jvm_poi_block_states(&call(), std::slice::from_ref(&block))
                .is_some()
        };
        assert!(answered(&[], None, false));
        // lootr's shape: handlers on the methods beside this one.
        assert!(answered(&["demo/HasPoi"], None, false));
        assert!(!answered(&["demo/States"], None, false));
        // The initializer alone is unbounded; only the read file, with its idle plugin, passes.
        let mut other = LITHIUM_SHA256;
        other[0] ^= 1;
        assert!(!answered(&[LITHIUM], None, true));
        assert!(!answered(&[LITHIUM], Some(other), true));
        assert!(!answered(&[LITHIUM], Some(LITHIUM_SHA256), false));
        assert!(answered(&[LITHIUM], Some(LITHIUM_SHA256), true));
        assert!(answered(
            &[LITHIUM, "demo/HasPoi"],
            Some(LITHIUM_SHA256),
            true
        ));
        // It excuses no other Mixin.
        assert!(!answered(
            &[LITHIUM, "demo/States"],
            Some(LITHIUM_SHA256),
            true
        ));
        host.install_game_mixins(GameMixins::Pending);
        assert!(
            host.jvm_poi_block_states(&call(), std::slice::from_ref(&block))
                .is_none()
        );
    }
}

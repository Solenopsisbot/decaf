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
//!
//! # `registerBlockStates`
//!
//! 26.3 runs `states.forEach(state -> register one)`, and for each state, in this order:
//! `previous = TYPE_BY_STATE.put(state, holder)`, then, if `previous` is not null,
//! `throw Util.pauseInIde(new IllegalStateException(String.format(Locale.ROOT, "%s is defined in
//! more than one PoI type", state)))`. A duplicate is therefore already replaced when it throws,
//! the states before it stay written, and the ones after it are not.
//!
//! The bridge keeps those writes (`bridge/poi_types.rs`) while [`StdHost::jvm_poi_writes_exact`]
//! holds: no Mixin on `PoiTypes` but the ones in [`READ_WHOLE`]. Any other could write the map from a
//! handler Decaf never runs, or be an accessor whose call never reaches the bridge.
//!
//! # `register`
//!
//! 26.3 runs, in this order: `type = new PoiType(states, tickets, range)`,
//! `Registry.register(registry, key, type)`, `registerBlockStates(registry.getOrThrow(key),
//! states)`, and returns `type`. Fabric API's `PoiHelper.register(id, tickets, range, blocks...)`
//! calls it with the blocks' possible states in one Guava set, the built-in registry and
//! `ResourceKey.create(Registries.POINT_OF_INTEREST_TYPE, id)`, and `register(id, tickets, range,
//! Iterable)` with the given states in such a set. The bridge runs the same steps
//! while [`StdHost::jvm_poi_writes_exact`] holds. Of the Mixins read whole only Friends and Foes'
//! runs in `register`: at each load of `type` it hands back that very object unless `key` is
//! `PoiTypes.BEEHIVE`, which [`StdHost::jvm_poi_registration`] never lets through.
//!
//! # WorldWeaver's interface on `PoiType`
//!
//! `PoiTypeMixin` adds `PoiTypeExtension` to the record, with one private field that starts null.
//! `wover_setTag` stores it and `wover_getTag` returns it. A `HEAD` handler on `is` answers true for
//! a state with the tag. So in a launch that surely applies it, a type test or cast to the interface
//! succeeds and `wover_setTag` returns. [`StdHost::jvm_poi_extension_exact`] asks for that Mixin and
//! allows Lootr's, whose one handler runs at the return of `is` and adds two fields of its own.
//! The interface's own file is pinned as well.
use super::*;
use crate::runtime::graph_mixins::digest;
use crate::runtime::helper_mixins::{Pin, pinned};

const POI_TYPE: &str = "net/minecraft/world/entity/ai/village/poi/PoiType";
const WOVER_POI_TYPE: &str = "de/ambertation/wover/poi/mixin/PoiTypeMixin";
const POI_EXTENSION: &str = "de/ambertation/wover/poi/api/PoiTypeExtension";
/// The Mixins on `PoiType` that were read whole.
pub(crate) const EXTENSION_PINS: &[Pin] = &[
    // `wover-block-api-26.302.2.jar` in `worldweaver-26.302.2.jar`
    Pin {
        target: POI_TYPE,
        mixin: WOVER_POI_TYPE,
        sha256: "c572397a5526aa43be9ae0582025a299437b654f39eb25051de077369b5629e2",
        declared: &[POI_EXTENSION],
        used: &[(
            POI_EXTENSION,
            "5d91afe2014b442b246b2f8611253115a4ef2984856588dc9a3d57a7ae178504",
        )],
        refmap: None,
        opened: None,
    },
    // `lootr-fabric-26.3-1.25.42.124.jar`
    Pin {
        target: POI_TYPE,
        mixin: "noobanidus/mods/lootr/common/mixin/poi/MixinPoiType",
        sha256: "1b194ec86b8a3d77bf341bd35fdd438fef1308c981aff306445bf4e2b46b02e8",
        declared: &[],
        used: &[],
        refmap: None,
        opened: None,
    },
];

const POI_TYPES: &str = "net/minecraft/world/entity/ai/village/poi/PoiTypes";
const POI_REGISTRY: &str = "minecraft:point_of_interest_type";
const GET_BLOCK_STATES: &str = "(Lnet/minecraft/world/level/block/Block;)Ljava/util/Set;";
const LITHIUM: &str =
    "net/caffeinemc/mods/lithium/fabric/mixin/collections/poi_types/PoiTypesMixin";
/// `lithium-fabric-0.26.5+mc26.3.jar`.
const LITHIUM_SHA256: [u8; 32] = [
    0x4d, 0x98, 0x9e, 0xd6, 0xa7, 0xa6, 0xc6, 0xf5, 0xa2, 0x9e, 0x97, 0x60, 0x0a, 0x15, 0x63, 0x94,
    0x6e, 0xa4, 0xa0, 0xdd, 0x2f, 0x03, 0x74, 0xb6, 0x7f, 0xa1, 0xb1, 0xde, 0x39, 0x8e, 0x08, 0xa1,
];

/// The Mixins on `PoiTypes` whose class files were read whole, by SHA-256. None changes
/// `registerBlockStates` or its lambda, and none puts a state in the map:
///
/// * Lithium copies the map into a `Reference2ReferenceOpenHashMap`. A verified state has one Java
///   object and compares by identity, so `put` answers and stores the same for it;
/// * Lootr's two handlers run at the returns of `forState` and `hasPoi`;
/// * Friends and Foes' `@ModifyVariable` in `register` swaps the beehive's `PoiType`, not its states;
/// * the other two are interfaces with one static `@Invoker` of `registerBlockStates`.
const READ_WHOLE: [(&str, [u8; 32]); 5] = [
    (LITHIUM, LITHIUM_SHA256),
    (
        // `lootr-fabric-26.3-1.25.42.124.jar`
        "noobanidus/mods/lootr/common/mixin/poi/MixinPoiTypes",
        [
            0x13, 0x6b, 0xa7, 0x43, 0x95, 0x5f, 0xe2, 0x3f, 0xca, 0x11, 0x9c, 0x12, 0xdb, 0xa4,
            0x3e, 0x18, 0xdb, 0xe1, 0xcc, 0x6a, 0xaf, 0x80, 0x3d, 0x3e, 0x91, 0x97, 0x4e, 0x5b,
            0x8f, 0x36, 0x66, 0xb9,
        ],
    ),
    (
        // `friendsandfoes-fabric-5.0.6+mc26.3.jar`
        "com/faboslav/friendsandfoes/common/mixin/PointOfInterestTypesMixin",
        [
            0x6f, 0x85, 0xe8, 0xad, 0xf5, 0x0f, 0x4e, 0x3b, 0x02, 0xb1, 0xcf, 0x7b, 0x86, 0xcb,
            0x9a, 0xe1, 0x5b, 0x5e, 0x67, 0x69, 0x23, 0x59, 0x00, 0x21, 0x31, 0x5c, 0xa5, 0x8d,
            0xe3, 0x22, 0x53, 0xc6,
        ],
    ),
    (
        "com/faboslav/friendsandfoes/fabric/mixin/PointOfInterestTypesAccessor",
        [
            0xf5, 0xbb, 0xbc, 0xc6, 0x5a, 0x5b, 0x85, 0xae, 0x05, 0x5e, 0xc7, 0x04, 0xb3, 0x43,
            0x97, 0x41, 0xda, 0x60, 0x20, 0x4c, 0xea, 0x3b, 0x60, 0xaf, 0x8f, 0xe4, 0x0b, 0xb1,
            0xae, 0xc8, 0x7b, 0xbe,
        ],
    ),
    (
        // `balm-fabric-26.3-26.3.0.4.jar`
        "net/blay09/mods/balm/fabric/internal/mixin/PoiTypesAccessor",
        [
            0x97, 0x40, 0x35, 0xc3, 0x8f, 0x0e, 0x16, 0xc4, 0x3b, 0xb0, 0x00, 0x9a, 0x6c, 0xea,
            0x51, 0x52, 0x94, 0x49, 0xf7, 0x58, 0xdf, 0xef, 0xdc, 0xd7, 0xb9, 0x35, 0xf1, 0xaa,
            0xad, 0x4d, 0x89, 0x67,
        ],
    ),
];

impl StdHost {
    /// Whether `PoiTypes.registerBlockStates` runs the 26.3 body on a map no selected Mixin on
    /// `PoiTypes` puts a state in (module docs). `Absent`: true; `Pending`: false.
    pub fn jvm_poi_writes_exact(&self) -> bool {
        match self.game_mixins() {
            crate::runtime::GameMixins::Absent => true,
            crate::runtime::GameMixins::Pending => false,
            crate::runtime::GameMixins::Selected(selection) => {
                selection.complete(POI_TYPES)
                    && selection.unlisted().is_empty()
                    && selection.on(POI_TYPES).iter().all(|selected| {
                        let mixin = selected.summary.mixin.as_str();
                        READ_WHOLE.iter().any(|(name, digest)| {
                            *name == mixin && self.launch_mixin_is(name, digest)
                        }) && self.mixin_plugin_edits_harmless(mixin)
                    })
            }
        }
    }

    /// Whether every `PoiType` of the game has WorldWeaver's `PoiTypeExtension` with the bodies in
    /// the module docs. Its Mixin has to be certain. Lootr's may be left open: it changes neither.
    pub fn jvm_poi_extension_exact(&self) -> bool {
        let crate::runtime::GameMixins::Selected(selection) = self.game_mixins() else {
            return false;
        };
        let (Some(edits), Some(launch), Some(classes)) = (
            self.possible_mixins(POI_TYPE),
            self.launch_mixin_decisions(),
            selection.launch_classes.as_ref(),
        ) else {
            return false;
        };
        let mut votes = launch
            .mixins_targeting(POI_TYPE)
            .iter()
            .filter(|(name, _)| name == WOVER_POI_TYPE)
            .peekable();
        votes.peek().is_some()
            && votes.all(|(_, certain)| *certain)
            && edits.iter().all(|edit| {
                pinned(EXTENSION_PINS, selection, POI_TYPE, &edit.summary).is_some_and(|pin| {
                    pin.used.iter().all(|&(name, sha256)| {
                        digest(sha256).is_some_and(|hash| classes.helpers.get(name) == Some(&hash))
                            && !self.entity_owner_hooked(name)
                            && self.pack_mixin_configs(name).is_empty()
                    })
                })
            })
    }

    /// Count that a tag WorldWeaver's `wover_setTag` put on a type changes nothing in the live world.
    /// The game would make the states of the tag's blocks points of interest of that type.
    pub fn note_poi_tag_undelivered(&mut self) {
        let _ = self.unknown_host_call(&MethodRef {
            owner: "decaf/PoiTypes".into(),
            name: "<tag not delivered>".into(),
            descriptor: "()V".into(),
        });
    }

    /// Count that a `registerBlockStates` call wrote states the live world does not get: Sunrise
    /// has no custom point of interest map, so no such state makes a record there. A key of
    /// its own, so the report does not read the answered call as support.
    pub fn note_poi_states_undelivered(&mut self) {
        let _ = self.unknown_host_call(&MethodRef {
            owner: "decaf/PoiTypes".into(),
            name: "<states not delivered>".into(),
            descriptor: "()V".into(),
        });
    }

    /// Count that a mod's point of interest type was registered here only: the live world's
    /// registry does not get it, whether or not the type has states.
    pub fn note_poi_type_undelivered(&mut self) {
        let _ = self.unknown_host_call(&MethodRef {
            owner: "decaf/PoiTypes".into(),
            name: "<type not delivered>".into(),
            descriptor: "()V".into(),
        });
    }

    /// Whether `PoiTypes.register` under `name` adds a new entry to the game's own registry.
    /// `name` is the `ResourceKey`, or the `Identifier` Fabric API's `PoiHelper` makes it from;
    /// `registry` is the operand, where the call has one. The game throws on a second
    /// registration before any state is written, and this host does not, so a key it has seen, and
    /// every `minecraft` key (vanilla's entries are not in its table), is not answered.
    pub fn jvm_poi_registration(&self, registry: Option<&Value>, name: &Value) -> bool {
        if registry.is_some_and(|value| *value != crate::runtime::host_registry::registry(POI_REGISTRY)) {
            return false;
        }
        let id = match registry {
            Some(_) => match crate::runtime::host_ids::resource_key_parts(name) {
                Some((of, id)) if of == POI_REGISTRY => id,
                _ => return false,
            },
            None => match crate::runtime::host_ids::identifier_key(name) {
                Some(id) => id.to_owned(),
                None => return false,
            },
        };
        id.split_once(':').is_some_and(|(namespace, path)| {
            !namespace.is_empty() && namespace != "minecraft" && !path.is_empty()
        }) && self.observed_registry_entry(POI_REGISTRY, &id).is_none()
    }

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
    use std::collections::{BTreeMap, BTreeSet};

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

    #[test]
    fn poi_writes_need_every_mixin_on_the_class_read_whole() {
        const TARGET: &str = "import org.spongepowered.asm.mixin.*;\n\
             @Mixin(targets = \"net.minecraft.world.entity.ai.village.poi.PoiTypes\")\n";
        // Only names and digests decide, so an empty body stands for each file.
        let mut sources: Vec<(String, String)> = READ_WHOLE
            .iter()
            .map(|(mixin, _)| {
                let (package, class) = mixin.rsplit_once('/').unwrap();
                (
                    format!("{mixin}.java"),
                    format!(
                        "package {}; {TARGET} public class {class} {{}}",
                        package.replace('/', ".")
                    ),
                )
            })
            .collect();
        sources.push((
            "demo/Quiet.java".into(),
            format!("package demo; {TARGET} public class Quiet {{}}"),
        ));
        let sources: Vec<(&str, &str)> = sources
            .iter()
            .map(|(name, body)| (name.as_str(), body.as_str()))
            .collect();
        let Some(classes) = javac("poi-writes", &sources) else {
            return;
        };
        let classes: BTreeMap<String, ClassFile> = classes
            .into_iter()
            .map(|(name, bytes)| (name, ClassFile::parse(&bytes).unwrap()))
            .collect();
        let mut host = StdHost::new();
        assert!(host.jvm_poi_writes_exact());
        // `changed`: a Mixin whose launch digest differs. `edits`: one whose plugin may edit.
        let mut exact = |mixins: &[&str], changed: Option<&str>, edits: Option<&str>| {
            let rows: BTreeMap<String, BTreeSet<String>> = mixins
                .iter()
                .map(|mixin| ((*mixin).to_owned(), [POI_TYPES.to_owned()].into()))
                .collect();
            let mut selection = Selection::build(&rows, vec![], &|name| classes.get(name));
            let mut launch = LaunchClasses::default();
            for mixin in mixins {
                let mut digest = READ_WHOLE
                    .iter()
                    .find(|(name, _)| name == mixin)
                    .map_or([7; 32], |(_, digest)| *digest);
                if changed == Some(*mixin) {
                    digest[0] ^= 1;
                }
                let edges = MixinInterfaces {
                    is_interface: false,
                    accessor: false,
                    declared: vec![],
                    soft: vec![],
                };
                launch.mixins.insert((*mixin).to_owned(), (digest, edges));
                if edits != Some(*mixin) {
                    selection.graph.harmless.insert((*mixin).to_owned());
                }
            }
            selection.launch_classes = Some(launch);
            host.install_game_mixins(GameMixins::Selected(selection.into()));
            host.jvm_poi_writes_exact()
        };
        let pack = READ_WHOLE.map(|(mixin, _)| mixin);
        assert!(exact(&[], None, None));
        assert!(exact(&pack, None, None));
        for mixin in pack {
            assert!(!exact(&pack, Some(mixin), None), "{mixin}");
            assert!(!exact(&pack, None, Some(mixin)), "{mixin}");
        }
        // One this module never read, though it touches nothing.
        assert!(!exact(&["demo/Quiet"], None, None));
        host.install_game_mixins(GameMixins::Pending);
        assert!(!host.jvm_poi_writes_exact());
    }

    #[test]
    fn a_poi_registration_needs_a_new_mod_key_of_the_games_registry() {
        use crate::runtime::{host_ids, host_registry};
        let mut host = StdHost::new();
        let registry = host_registry::registry(POI_REGISTRY);
        let key = |of: &str, id: &str| host_ids::resource_key_named(of, id);
        let torch = key(POI_REGISTRY, "demo:torch");
        let id = host_ids::identifier_of_text("demo:torch");
        assert!(host.jvm_poi_registration(Some(&registry), &torch));
        assert!(host.jvm_poi_registration(None, &id));
        for (registry, name) in [
            // Friends and Foes' handler changes this one, and the game holds it already.
            (Some(&registry), key(POI_REGISTRY, "minecraft:beehive")),
            (None, host_ids::identifier_of_text("minecraft:beehive")),
            (Some(&registry), key("minecraft:block", "demo:torch")),
            (
                Some(&host_registry::registry("minecraft:block")),
                torch.clone(),
            ),
            (Some(&Value::Ref(None)), torch.clone()),
            (Some(&registry), Value::Ref(None)),
            // Each form is read as its own operand type only.
            (Some(&registry), id.clone()),
            (None, torch.clone()),
            (None, Value::Ref(None)),
        ] {
            assert!(!host.jvm_poi_registration(registry, &name), "{name:?}");
        }
        // Another registry's entry of the same id is no duplicate.
        let value = Value::Ref(Some("type".into()));
        host.record_observed_registry("minecraft:block", "demo:torch".into(), value.clone());
        assert!(host.jvm_poi_registration(Some(&registry), &torch));
        host.record_observed_registry(POI_REGISTRY, "demo:torch".into(), value);
        assert!(!host.jvm_poi_registration(Some(&registry), &torch));
        assert!(!host.jvm_poi_registration(None, &id));
        assert!(host.jvm_poi_registration(Some(&registry), &key(POI_REGISTRY, "demo:lamp")));
        assert_eq!(host.unknown_host_call_count(), 0);
    }

    #[test]
    fn an_undelivered_poi_type_has_its_own_count() {
        let mut host = StdHost::new();
        host.note_poi_type_undelivered();
        assert_eq!(
            host.unknown_host_calls(),
            [("decaf/PoiTypes#<type not delivered>()V".to_owned(), 1)]
        );
    }

    const LOOTR_POI_TYPE: &str = "noobanidus/mods/lootr/common/mixin/poi/MixinPoiType";
    const WOVER_EDIT: (&str, &str) = (WOVER_POI_TYPE, POI_TYPE);
    const LOOTR_EDIT: (&str, &str) = (LOOTR_POI_TYPE, POI_TYPE);

    #[test]
    fn the_poi_extension_needs_wovers_certain_mixin_and_no_unread_one() {
        use crate::runtime::helper_mixins::tests::{launch_with, row};
        // Only names, shapes and digests decide. The real files are in the ignored test below.
        let Some(files) = javac(
            "poi-extension",
            &[
                (
                    "net/minecraft/world/entity/ai/village/poi/PoiType.java",
                    "package net.minecraft.world.entity.ai.village.poi; public class PoiType {}",
                ),
                (
                    "de/ambertation/wover/poi/api/PoiTypeExtension.java",
                    "package de.ambertation.wover.poi.api; public interface PoiTypeExtension {}",
                ),
                (
                    "de/ambertation/wover/poi/mixin/PoiTypeMixin.java",
                    "package de.ambertation.wover.poi.mixin;\n\
                     @org.spongepowered.asm.mixin.Mixin(net.minecraft.world.entity.ai.village.poi.PoiType.class)\n\
                     public class PoiTypeMixin implements de.ambertation.wover.poi.api.PoiTypeExtension {}",
                ),
                (
                    "noobanidus/mods/lootr/common/mixin/poi/MixinPoiType.java",
                    "package noobanidus.mods.lootr.common.mixin.poi;\n\
                     @org.spongepowered.asm.mixin.Mixin(net.minecraft.world.entity.ai.village.poi.PoiType.class)\n\
                     public class MixinPoiType {}",
                ),
                (
                    "demo/Quiet.java",
                    "package demo;\n\
                     @org.spongepowered.asm.mixin.Mixin(net.minecraft.world.entity.ai.village.poi.PoiType.class)\n\
                     public class Quiet {}",
                ),
                (
                    "demo/OnExtension.java",
                    "package demo;\n\
                     @org.spongepowered.asm.mixin.Mixin(de.ambertation.wover.poi.api.PoiTypeExtension.class)\n\
                     public interface OnExtension {}",
                ),
            ],
        ) else {
            return;
        };
        // `changed`: a file that is not the pinned one. The other pinned names get their digests.
        let host = |selected: &[(&str, &str)], rows: &[String], changed: Option<&str>| {
            launch_with(&files, selected, rows, |selection| {
                let classes = selection.launch_classes.as_mut().unwrap();
                // Production found the interface's file only for the Mixin that adds it.
                assert_eq!(
                    classes.helpers.contains_key(POI_EXTENSION),
                    selected.contains(&WOVER_EDIT)
                );
                let known = EXTENSION_PINS.iter().flat_map(|pin| {
                    std::iter::once((pin.mixin, pin.sha256)).chain(pin.used.iter().copied())
                });
                for (name, sha256) in known.filter(|(name, _)| changed != Some(*name)) {
                    let hash = digest(sha256).unwrap();
                    if let Some(found) = classes.mixins.get_mut(name) {
                        found.0 = hash;
                    }
                    if let Some(found) = classes.helpers.get_mut(name) {
                        *found = hash;
                    }
                }
                // The warm launch reads the same proof back.
                *selection = Selection::from_bytes(&selection.to_bytes()).unwrap();
            })
        };
        let exact = |selected: &[(&str, &str)], changed: Option<&str>| {
            let rows: Vec<_> = selected.iter().map(|&edit| row("1", edit)).collect();
            host(selected, &rows, changed).jvm_poi_extension_exact()
        };
        let pack = [WOVER_EDIT, LOOTR_EDIT];
        assert!(exact(&[WOVER_EDIT], None));
        assert!(exact(&pack, None));
        assert!(!exact(&[], None));
        assert!(!exact(&[LOOTR_EDIT], None));
        for name in [WOVER_POI_TYPE, LOOTR_POI_TYPE, POI_EXTENSION] {
            assert!(!exact(&pack, Some(name)), "{name}");
        }
        assert!(!exact(&[WOVER_EDIT, ("demo/Quiet", POI_TYPE)], None));
        assert!(!exact(
            &[WOVER_EDIT, ("demo/OnExtension", POI_EXTENSION)],
            None
        ));
        // Whether each surely applies.
        for (wover, lootr, expected) in [("1", "0", true), ("0", "1", false)] {
            let rows = [row(wover, WOVER_EDIT), row(lootr, LOOTR_EDIT)];
            assert_eq!(host(&pack, &rows, None).jvm_poi_extension_exact(), expected);
        }
        // A target that may have more, a Mixin the selection lacks, and one added later.
        let sure = row("1", WOVER_EDIT);
        for more in [format!("?\t{POI_TYPE}"), row("0", LOOTR_EDIT)] {
            let rows = [sure.clone(), more];
            assert!(
                !host(&[WOVER_EDIT], &rows, None).jvm_poi_extension_exact(),
                "{rows:?}"
            );
        }
        let mut host = host(&[WOVER_EDIT], &[sure], None);
        assert!(host.jvm_poi_extension_exact());
        assert_eq!(host.unknown_host_call_count(), 0);
        host.note_late_selection();
        assert!(!host.jvm_poi_extension_exact());
        host.install_game_mixins(GameMixins::Pending);
        assert!(!host.jvm_poi_extension_exact());
        // Without a launch no class has the interface.
        assert!(!StdHost::new().jvm_poi_extension_exact());
    }

    #[test]
    #[ignore = "requires the Fabric 198 mod jars in DECAF_FACTORY_HELPER_JARS"]
    fn the_packs_poi_type_files_are_the_listed_ones() {
        use crate::runtime::helper_mixins::tests::{launch_with, pack_files, row};
        let files = pack_files(EXTENSION_PINS);
        let pack = [WOVER_EDIT, LOOTR_EDIT];
        let rows = pack.map(|edit| row("1", edit));
        let exact = |files: &BTreeMap<String, Vec<u8>>| {
            launch_with(files, &pack, &rows, |_| {}).jvm_poi_extension_exact()
        };
        assert!(exact(&files));
        for name in [WOVER_POI_TYPE, LOOTR_POI_TYPE, POI_EXTENSION] {
            let mut changed = files.clone();
            let bytes = changed.get_mut(name).unwrap();
            // Only the text of the SourceFile attribute differs.
            let at = bytes.windows(5).position(|w| w == b".java").unwrap();
            bytes[at + 1] = b'J';
            assert!(!exact(&changed), "{name}");
        }
    }

    #[test]
    fn an_undelivered_poi_tag_has_its_own_count() {
        let mut host = StdHost::new();
        host.note_poi_tag_undelivered();
        assert_eq!(
            host.unknown_host_calls(),
            [("decaf/PoiTypes#<tag not delivered>()V".to_owned(), 1)]
        );
    }

    #[test]
    fn undelivered_poi_states_have_their_own_count() {
        let mut host = StdHost::new();
        host.note_poi_states_undelivered();
        host.note_poi_states_undelivered();
        assert_eq!(
            host.unknown_host_calls(),
            [("decaf/PoiTypes#<states not delivered>()V".to_owned(), 2)]
        );
    }
}

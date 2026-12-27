//! The Java a declared block keeps that an engine without block parts does not run.
//!
//! A typed declaration carries a block's template, settings and states. What the block's class
//! does when it is placed, used, broken or updated is Java, and it runs only through a Sunrise
//! block part. The HotSpot engine attaches none, so such a block is in the game with its
//! template's behaviour instead of its own. [`NativeJar::undelivered_block_code`] names the
//! methods that are lost, so the report says which behaviour is missing. It answers nothing and
//! changes no declaration: a drop or a state is never guessed from a method's name.
//!
//! Only methods a mod's classes declare are listed. A vanilla subclass (`new StairBlock(..)`)
//! declares none of its own, and a method a Mixin adds is not seen.

use super::*;

/// The methods looked for: what they decide, name and descriptor (26.3 `Block` and
/// `BlockBehaviour`, javap).
const METHODS: [(&str, &str, &str); 20] = [
    (
        "placement",
        "getStateForPlacement",
        "(Lnet/minecraft/world/item/context/BlockPlaceContext;)Lnet/minecraft/world/level/block/state/BlockState;",
    ),
    (
        "placement",
        "canBeReplaced",
        "(Lnet/minecraft/world/level/block/state/BlockState;Lnet/minecraft/world/item/context/BlockPlaceContext;)Z",
    ),
    (
        "placement",
        "canSurvive",
        "(Lnet/minecraft/world/level/block/state/BlockState;Lnet/minecraft/world/level/LevelReader;Lnet/minecraft/core/BlockPos;)Z",
    ),
    (
        "placement",
        "setPlacedBy",
        "(Lnet/minecraft/world/level/Level;Lnet/minecraft/core/BlockPos;Lnet/minecraft/world/level/block/state/BlockState;Lnet/minecraft/world/entity/LivingEntity;Lnet/minecraft/world/item/ItemStack;)V",
    ),
    (
        "placement",
        "onPlace",
        "(Lnet/minecraft/world/level/block/state/BlockState;Lnet/minecraft/world/level/Level;Lnet/minecraft/core/BlockPos;Lnet/minecraft/world/level/block/state/BlockState;Z)V",
    ),
    (
        "use",
        "useItemOn",
        "(Lnet/minecraft/world/item/ItemStack;Lnet/minecraft/world/level/block/state/BlockState;Lnet/minecraft/world/level/Level;Lnet/minecraft/core/BlockPos;Lnet/minecraft/world/entity/player/Player;Lnet/minecraft/world/InteractionHand;Lnet/minecraft/world/phys/BlockHitResult;)Lnet/minecraft/world/InteractionResult;",
    ),
    (
        "use",
        "useWithoutItem",
        "(Lnet/minecraft/world/level/block/state/BlockState;Lnet/minecraft/world/level/Level;Lnet/minecraft/core/BlockPos;Lnet/minecraft/world/entity/player/Player;Lnet/minecraft/world/phys/BlockHitResult;)Lnet/minecraft/world/InteractionResult;",
    ),
    (
        "use",
        "attack",
        "(Lnet/minecraft/world/level/block/state/BlockState;Lnet/minecraft/world/level/Level;Lnet/minecraft/core/BlockPos;Lnet/minecraft/world/entity/player/Player;)V",
    ),
    (
        "harvest",
        "playerWillDestroy",
        "(Lnet/minecraft/world/level/Level;Lnet/minecraft/core/BlockPos;Lnet/minecraft/world/level/block/state/BlockState;Lnet/minecraft/world/entity/player/Player;)Lnet/minecraft/world/level/block/state/BlockState;",
    ),
    (
        "harvest",
        "playerDestroy",
        "(Lnet/minecraft/server/level/ServerLevel;Lnet/minecraft/server/level/ServerPlayer;Lnet/minecraft/core/BlockPos;Lnet/minecraft/world/level/block/state/BlockState;Lnet/minecraft/world/level/block/entity/BlockEntity;Lnet/minecraft/world/item/ItemStack;)V",
    ),
    (
        "harvest",
        "getDrops",
        "(Lnet/minecraft/world/level/block/state/BlockState;Lnet/minecraft/world/level/storage/loot/LootParams$Builder;)Ljava/util/List;",
    ),
    (
        "harvest",
        "spawnAfterBreak",
        "(Lnet/minecraft/world/level/block/state/BlockState;Lnet/minecraft/server/level/ServerLevel;Lnet/minecraft/core/BlockPos;Lnet/minecraft/world/item/ItemStack;Z)V",
    ),
    (
        "harvest",
        "destroy",
        "(Lnet/minecraft/world/level/LevelAccessor;Lnet/minecraft/core/BlockPos;Lnet/minecraft/world/level/block/state/BlockState;)V",
    ),
    (
        "neighbours",
        "neighborChanged",
        "(Lnet/minecraft/world/level/block/state/BlockState;Lnet/minecraft/world/level/Level;Lnet/minecraft/core/BlockPos;Lnet/minecraft/world/level/block/Block;Lnet/minecraft/world/level/redstone/Orientation;Z)V",
    ),
    (
        "neighbours",
        "updateShape",
        "(Lnet/minecraft/world/level/block/state/BlockState;Lnet/minecraft/world/level/LevelReader;Lnet/minecraft/world/level/ScheduledTickAccess;Lnet/minecraft/core/BlockPos;Lnet/minecraft/core/Direction;Lnet/minecraft/core/BlockPos;Lnet/minecraft/world/level/block/state/BlockState;Lnet/minecraft/util/RandomSource;)Lnet/minecraft/world/level/block/state/BlockState;",
    ),
    (
        "neighbours",
        "isSignalSource",
        "(Lnet/minecraft/world/level/block/state/BlockState;)Z",
    ),
    (
        "neighbours",
        "getSignal",
        "(Lnet/minecraft/world/level/block/state/BlockState;Lnet/minecraft/world/level/BlockGetter;Lnet/minecraft/core/BlockPos;Lnet/minecraft/core/Direction;)I",
    ),
    (
        "neighbours",
        "getDirectSignal",
        "(Lnet/minecraft/world/level/block/state/BlockState;Lnet/minecraft/world/level/BlockGetter;Lnet/minecraft/core/BlockPos;Lnet/minecraft/core/Direction;)I",
    ),
    (
        "shape",
        "getShape",
        "(Lnet/minecraft/world/level/block/state/BlockState;Lnet/minecraft/world/level/BlockGetter;Lnet/minecraft/core/BlockPos;Lnet/minecraft/world/phys/shapes/CollisionContext;)Lnet/minecraft/world/phys/shapes/VoxelShape;",
    ),
    (
        "shape",
        "getCollisionShape",
        "(Lnet/minecraft/world/level/block/state/BlockState;Lnet/minecraft/world/level/BlockGetter;Lnet/minecraft/core/BlockPos;Lnet/minecraft/world/phys/shapes/CollisionContext;)Lnet/minecraft/world/phys/shapes/VoxelShape;",
    ),
];

/// One mod block class with Java of its own, and the declared blocks built from it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UndeliveredBlockCode {
    /// The class the blocks were constructed as (internal name).
    pub class: String,
    /// The first class of its chain that is not a mod's, where the walk ended.
    pub base: String,
    /// The declared blocks' ids, in registration order.
    pub blocks: Vec<String>,
    /// The methods the chain declares, by what they decide.
    pub methods: BTreeMap<&'static str, Vec<&'static str>>,
}

impl UndeliveredBlockCode {
    /// Whether the whole mod part of the chain was read. Otherwise `base` is a class no jar
    /// holds, and it may declare more.
    pub fn complete(&self) -> bool {
        self.base.starts_with("net/minecraft/")
    }
}

impl NativeJar {
    /// The mod block classes behind `host`'s typed block declarations whose own Java is not in
    /// the declaration. A class with none of [`METHODS`] is left out if its chain was read to
    /// the game's own class.
    pub fn undelivered_block_code(&self, host: &StdHost) -> Vec<UndeliveredBlockCode> {
        let mut by_class: BTreeMap<String, UndeliveredBlockCode> = BTreeMap::new();
        for entry in host.registrations() {
            if entry.registry != "minecraft:block"
                || !matches!(entry.declaration, Some(RegistryDeclaration::Block { .. }))
            {
                continue;
            }
            let Some(class) = jar_object::value_marker_class(&entry.value) else {
                continue;
            };
            by_class
                .entry(class.to_owned())
                .or_insert_with(|| self.block_class_code(class, host))
                .blocks
                .push(entry.id.clone());
        }
        by_class
            .into_values()
            .filter(|found| !found.methods.is_empty() || !found.complete())
            .collect()
    }

    fn block_class_code(&self, class: &str, host: &StdHost) -> UndeliveredBlockCode {
        const ACC_PRIVATE: u16 = 0x0002;
        let linked = Host::linked_class_table(host).cloned().unwrap_or_default();
        let mut current = class.to_owned();
        let mut declared = [false; METHODS.len()];
        for _ in 0..MAX_SUPERCLASS_WALK {
            let file = self.classes.get(&current).or_else(|| {
                if Host::models_class(host, &current) {
                    None
                } else {
                    linked.get(&current)
                }
            });
            let Some(file) = file else {
                break;
            };
            for (found, (_, name, descriptor)) in declared.iter_mut().zip(METHODS) {
                *found |= file.method(name, descriptor).is_some_and(|method| {
                    !method.is_static() && (method.access & ACC_PRIVATE) == 0
                });
            }
            if file.super_name.is_empty() || file.super_name == current {
                break;
            }
            current = file.super_name.clone();
        }
        let mut methods: BTreeMap<_, Vec<_>> = BTreeMap::new();
        for (_, (decides, name, _)) in declared.iter().zip(METHODS).filter(|(found, _)| **found) {
            methods.entry(decides).or_default().push(name);
        }
        UndeliveredBlockCode {
            class: class.to_owned(),
            base: current,
            blocks: Vec::new(),
            methods,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BLOCK: &str = "net/minecraft/world/level/block/Block";
    const PUBLIC: u16 = 1;

    fn descriptor(name: &str) -> &'static str {
        METHODS.iter().find(|row| row.1 == name).unwrap().2
    }

    /// A class file with `methods` (access, name, descriptor) and no code.
    fn class(name: &str, parent: &str, methods: &[(u16, &str, &str)]) -> ClassFile {
        let mut out = vec![0xCA, 0xFE, 0xBA, 0xBE, 0, 0, 0, 52];
        let mut put = |value: usize| out.extend((value as u16).to_be_bytes());
        put(5 + 2 * methods.len());
        let mut utf8 = |text: &str| {
            out.push(1);
            out.extend((text.len() as u16).to_be_bytes());
            out.extend(text.as_bytes());
        };
        utf8(name); // 1
        utf8(parent); // 2
        for (_, name, descriptor) in methods {
            utf8(name);
            utf8(descriptor);
        }
        let first_class = 3 + 2 * methods.len();
        out.extend([7, 0, 1, 7, 0, 2]);
        let mut put = |value: usize| out.extend((value as u16).to_be_bytes());
        // Access, this, super, no interfaces, no fields.
        for value in [0x21, first_class, first_class + 1, 0, 0, methods.len()] {
            put(value);
        }
        for (index, (access, ..)) in methods.iter().enumerate() {
            for value in [usize::from(*access), 3 + 2 * index, 4 + 2 * index, 0] {
                put(value);
            }
        }
        put(0);
        ClassFile::parse(&out).unwrap()
    }

    /// Registers `demo:<id>` as an object of `class`, typed or not.
    fn register(host: &mut StdHost, id: &str, class: &str, typed: bool) {
        host.registrations.push(RegistryEntry {
            registry: "minecraft:block".to_owned(),
            id: format!("demo:{id}"),
            value: Value::Host(HostRef::new(
                HostKind::JarObject,
                format!("{class}#{:02}", host.registrations.len() + 1),
            )),
            declaration: typed.then(|| RegistryDeclaration::Block {
                template: INFERRED_BLOCK_TEMPLATE.to_owned(),
                properties: BTreeMap::new(),
                item: true,
            }),
        });
    }

    /// The method shape of Macaw's `GarageDoor` (mcw-doors 1.1.5, javap).
    #[test]
    fn a_blocks_own_placement_use_and_drop_are_named() {
        let own = [
            "getShape",
            "getCollisionShape",
            "useItemOn",
            "neighborChanged",
            "playerWillDestroy",
            "getStateForPlacement",
        ]
        .map(|name| (PUBLIC, name, descriptor(name)));
        let mut host = StdHost::new();
        host.link_classes("fixture", [class("demo/Garage", BLOCK, &own)])
            .unwrap();
        register(&mut host, "white", "demo/Garage", true);
        register(&mut host, "plain", BLOCK, true);
        register(&mut host, "black", "demo/Garage", true);
        register(&mut host, "undeclared", "demo/Garage", false);

        let found = NativeJar::default().undelivered_block_code(&host);
        assert_eq!(
            found,
            [UndeliveredBlockCode {
                class: "demo/Garage".to_owned(),
                base: BLOCK.to_owned(),
                blocks: vec!["demo:white".to_owned(), "demo:black".to_owned()],
                methods: BTreeMap::from([
                    ("harvest", vec!["playerWillDestroy"]),
                    ("neighbours", vec!["neighborChanged"]),
                    ("placement", vec!["getStateForPlacement"]),
                    ("shape", vec!["getShape", "getCollisionShape"]),
                    ("use", vec!["useItemOn"]),
                ]),
            }]
        );
        assert!(found[0].complete());
        // Naming them counts nothing: the engine already counted the unbound block.
        assert!(host.unknown_host_calls().is_empty());
    }

    #[test]
    fn only_real_overrides_count_and_an_unread_parent_is_said() {
        let mut host = StdHost::new();
        host.link_classes(
            "fixture",
            [
                class(
                    "demo/Base",
                    BLOCK,
                    &[(PUBLIC, "useWithoutItem", descriptor("useWithoutItem"))],
                ),
                class("demo/Child", "demo/Base", &[]),
                class(
                    "demo/Helpers",
                    BLOCK,
                    &[
                        (PUBLIC, "useItemOn", "()V"),
                        (2, "destroy", descriptor("destroy")),
                        (9, "getDrops", descriptor("getDrops")),
                    ],
                ),
                class("demo/Orphan", "absent/Library", &[]),
            ],
        )
        .unwrap();
        register(&mut host, "child", "demo/Child", true);
        register(&mut host, "helpers", "demo/Helpers", true);
        register(&mut host, "orphan", "demo/Orphan", true);

        let found = NativeJar::default().undelivered_block_code(&host);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].class, "demo/Child");
        assert_eq!(
            found[0].methods,
            BTreeMap::from([("use", vec!["useWithoutItem"])])
        );
        assert_eq!(found[1].class, "demo/Orphan");
        assert_eq!(found[1].base, "absent/Library");
        assert!(found[1].methods.is_empty() && !found[1].complete());
    }
}

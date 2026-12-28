//! What a block built by a mod as a vanilla `CarpetBlock`, `IronBarsBlock`,
//! `StainedGlassPaneBlock`, `FenceBlock` or `FenceGateBlock` itself declares.
//!
//! 26.3 (javap). Each constructor calls its way down to `Block.<init>` with the builder it was
//! handed and registers the default [`bases`] pins. A pane keeps its dye, which only
//! `getColor` returns (the beacon's beam). A gate first writes `type.soundType()` to the builder
//! (0..6), as a door does, and keeps `type` for the two sounds of opening and closing. So such a
//! block is its builder's settings, the class's state properties and that one argument. A vanilla
//! block of the very same class and argument has the rest: the shapes, the placement, the joining,
//! the water, the leash knot and the redstone. The declaration names that block as its template.
//! Sunrise refuses a property declared twice, so the template's are left out.
//!
//! Only an object of exactly the class takes the template. A subclass brings its own methods.
//!
//! **What the template lends.** Sunrise copies more than the block's settings from it: the fire odds
//! of `FireBlock.bootStrap`'s table, which holds `oak_fence` and every overworld gate at (5, 20). A
//! mod's fence of any wood is in no such table, so it never burns unless the mod registers it
//! (`fire_twins.rs`). `crimson_fence` and `crimson_fence_gate` are the same classes with the same
//! shapes and no odds. A gate's two sounds are its wood's, and are declared where the template's
//! differ.
//!
//! **Solidity.** `crimson_fence` is built with `forceSolidOn`, and no declaration can take that back.
//! It changes nothing: `calculateSolid` answers true anyway for a collision shape at least one
//! block high (126..144), and every state of a fence has its post, which is one and a half
//! (`FenceBlock.<init>` 9). An open gate has no collision shape at all, so there the template's
//! flag is counted, unless the gate's own builder forced it too ([`lend`]).
//!
//! **Joining.** A fence joins by the tags `fences` and `wooden_fences`, bars and panes by the class
//! and the tag `walls`. Tags are data of the mod's jar, delivered as every other tag of a block is:
//! no constructor or registration sets one. What a Mixin makes of the joining is counted
//! ([`CONNECTIONS`]).
use super::*;
use crate::runtime::holder_blocks::plain_behaviour;

const TEMPLATE: &str = "__template";
pub(crate) const FENCE_CLASS: &str = FENCE;
pub(crate) const BARS_CLASS: &str = BARS;
pub(crate) const PANE_CLASS: &str = PANE;
pub(crate) const GATE_CLASS: &str = GATE;
const CARPET: &str = bases::CARPET;
const BARS: &str = bases::IRON_BARS;
const PANE: &str = bases::STAINED_PANE;
const GATE: &str = bases::FENCE_GATE;
const WOOD_TYPE: &str = "net/minecraft/world/level/block/state/properties/WoodType";
const DYE: &str = "net/minecraft/world/item/DyeColor";

const FLAG: &[&str] = &["true", "false"];
/// Name, `BlockStateProperties` field, values, default.
type State = (
    &'static str,
    &'static str,
    &'static [&'static str],
    &'static str,
);
const SIDES: &[State] = &[
    ("north", "NORTH", FLAG, "false"),
    ("east", "EAST", FLAG, "false"),
    ("west", "WEST", FLAG, "false"),
    ("south", "SOUTH", FLAG, "false"),
    ("waterlogged", "WATERLOGGED", FLAG, "false"),
];
const GATE_STATES: &[State] = &[
    (
        "facing",
        "HORIZONTAL_FACING",
        &["north", "south", "west", "east"],
        "north",
    ),
    ("open", "OPEN", FLAG, "false"),
    ("powered", "POWERED", FLAG, "false"),
    ("in_wall", "IN_WALL", FLAG, "false"),
];

const DYES: [&str; 16] = [
    "WHITE",
    "ORANGE",
    "MAGENTA",
    "LIGHT_BLUE",
    "YELLOW",
    "LIME",
    "PINK",
    "GRAY",
    "LIGHT_GRAY",
    "CYAN",
    "PURPLE",
    "BLUE",
    "BROWN",
    "GREEN",
    "RED",
    "BLACK",
];

/// What the builder of either gate template has beyond `of()` and the settings every declaration
/// writes out (`Blocks.<clinit>`). The gate's sound is the type's.
const GATE_LENDS: &[&str] = &["mapColor", "forceSolidOn", "instrument"];
/// `WoodType.<clinit>`'s two sounds: opening, closing.
const WOODEN: [&str; 2] = [
    "minecraft:block.fence_gate.open",
    "minecraft:block.fence_gate.close",
];
const CHERRY: [&str; 2] = [
    "minecraft:block.cherry_wood_fence_gate.open",
    "minecraft:block.cherry_wood_fence_gate.close",
];
const BAMBOO: [&str; 2] = [
    "minecraft:block.bamboo_wood_fence_gate.open",
    "minecraft:block.bamboo_wood_fence_gate.close",
];
const NETHER: [&str; 2] = [
    "minecraft:block.nether_wood_fence_gate.open",
    "minecraft:block.nether_wood_fence_gate.close",
];
const CRIMSON_GATE: &str = "minecraft:crimson_fence_gate";
/// Each `WoodType` constant, the vanilla gate that has its `soundType`, and its sounds of opening
/// and closing.
const GATES: [(&str, &str, [&str; 2]); 13] = [
    ("OAK", "minecraft:oak_fence_gate", WOODEN),
    ("SPRUCE", "minecraft:spruce_fence_gate", WOODEN),
    ("BIRCH", "minecraft:birch_fence_gate", WOODEN),
    ("JUNGLE", "minecraft:jungle_fence_gate", WOODEN),
    ("ACACIA", "minecraft:acacia_fence_gate", WOODEN),
    ("CHERRY", "minecraft:cherry_fence_gate", CHERRY),
    ("DARK_OAK", "minecraft:dark_oak_fence_gate", WOODEN),
    ("PALE_OAK", "minecraft:pale_oak_fence_gate", WOODEN),
    ("MANGROVE", "minecraft:mangrove_fence_gate", WOODEN),
    ("POPLAR", "minecraft:poplar_fence_gate", WOODEN),
    ("BAMBOO", "minecraft:bamboo_fence_gate", BAMBOO),
    ("CRIMSON", CRIMSON_GATE, NETHER),
    ("WARPED", "minecraft:warped_fence_gate", NETHER),
];
/// On the block's own record: the `WoodType` constant a gate was built with.
const WOOD: &str = "__wood";

/// The block was kept, and its states or default were changed since.
pub(crate) const UNPROVEN: &str = "net/minecraft/core/Registry#register minecraft:block: the states of the vanilla carpet, fence, gate or pane are not known to be the template's";
/// A selected Mixin may change an answer the block's joining asks for.
pub(crate) const CONNECTIONS: &str = "net/minecraft/core/Registry#register minecraft:block: a Mixin may change which blocks the declared fence or pane connects to";

/// Farmer's Delight Refabricated 3.6.30's two Mixins for its rope fence and gate and Snow! Real
/// Magic 26.3.4's accessor, by target, name and content ([`HostContext::read_on`]).
const READ: [(&str, &str, &str); 3] = [
    (
        FENCE,
        "vectorwing/farmersdelight/common/mixin/RopeFenceConnectionMixin",
        "35f7f34a52d003174e68fee9b8e41d3f979bbe76b2d0d0a32dbe8e08b08ca528",
    ),
    (
        GATE,
        "vectorwing/farmersdelight/common/mixin/refabricated/FenceGateBlockMixin",
        "9c3fef253b12c3fb1995b131a97e719df7bd76a1b3329b976be31ac8a6414415",
    ),
    (
        GATE,
        GATE_TYPE,
        "e47124cbe8eee7862dc0de4b81d0d1e37838eb495b55cbb1c80d210bfba0143d",
    ),
];
const GATE_TYPE: &str = "snownee/snow/mixin/FenceGateBlockAccess";
/// The one class of the jar that calls the accessor.
const GATE_TYPE_USER: (&str, &str) = (
    "snownee/snow/block/SnowFenceGateBlock",
    "abb8e01bb23f4a7fb2d41e2f2d9dbb48f4812dcf7d8e024f579a5cd1fc697ec2",
);

fn states(class: &str) -> Option<&'static [State]> {
    Some(match class {
        CARPET => &[],
        BARS | PANE | FENCE => SIDES,
        GATE => GATE_STATES,
        _ => return None,
    })
}

/// The constructor of an exact `class` this module reads, and nothing else.
fn constructor(ctor: &MethodRef) -> bool {
    match ctor.owner.as_str() {
        CARPET | BARS | FENCE => ctor.descriptor == PROPS_CTOR,
        PANE => ctor.descriptor == bases::DYED_CTOR,
        GATE => ctor.descriptor == bases::FENCE_GATE_CTOR,
        _ => false,
    }
}

/// The vanilla block of `class` built with the same first argument, the constant named `constant`,
/// and what its own builder has that a declaration may leave out.
fn template(class: &str, constant: Option<&str>) -> Option<(String, &'static [&'static str])> {
    Some(match class {
        CARPET => (
            "minecraft:moss_carpet".to_owned(),
            &["mapColor", "sound", "pushReaction"],
        ),
        BARS => ("minecraft:glass_pane".to_owned(), &["instrument", "sound"]),
        PANE => {
            let dye = DYES.iter().find(|name| Some(**name) == constant)?;
            (
                format!("minecraft:{}_stained_glass_pane", dye.to_lowercase()),
                &["instrument", "sound"],
            )
        }
        FENCE => (
            "minecraft:crimson_fence".to_owned(),
            &["mapColor", "instrument", "sound"],
        ),
        GATE => {
            GATES.iter().find(|(name, ..)| Some(*name) == constant)?;
            (CRIMSON_GATE.to_owned(), GATE_LENDS)
        }
        _ => return None,
    })
}

/// The class of the vanilla block `id`. `Blocks.STAINED_GLASS_PANE` is a collection, so its
/// members are not among [`crate::runtime::vanilla_blocks::block_class`]'s.
pub(crate) fn template_class(id: &str) -> Option<&'static str> {
    crate::runtime::vanilla_blocks::block_class(id).or_else(|| {
        let dye = id
            .strip_prefix("minecraft:")?
            .strip_suffix("_stained_glass_pane")?;
        DYES.iter()
            .any(|name| name.to_lowercase() == dye)
            .then_some(PANE)
    })
}

/// Whether `class` is one of the five.
pub(crate) fn handles(class: &str) -> bool {
    states(class).is_some()
}

/// Whether `property` is already on the template `builder`'s block was given.
pub(crate) fn on_template(builder: &BuilderSettings, property: &str) -> bool {
    builder
        .get(TEMPLATE)
        .and_then(|id| template_class(id))
        .and_then(states)
        .is_some_and(|states| states.iter().any(|(name, ..)| *name == property))
}

impl StdHost {
    /// Whether `block` is an object of exactly one of the five classes that
    /// [`HostContext::retain_exact_kind`] kept.
    pub(crate) fn is_retained_exact_kind(&self, block: &Value) -> bool {
        // An object, never text that spells its key.
        jar_object::object_class(block).is_some_and(|class| {
            handles(class)
                && expect_ref(block).is_some_and(|marker| {
                    self.exact_kind_states(class, marker)
                        && self
                            .block_property_builders
                            .get(marker)
                            .is_some_and(|row| row.contains_key(TEMPLATE))
                })
        })
    }

    /// Whether the block's committed definition and present default are those of `class`.
    fn exact_kind_states(&self, class: &str, marker: &str) -> bool {
        let Some(expected) = states(class) else {
            return false;
        };
        let given = self.block_default_states.get(marker);
        self.jvm_block_owners
            .get(marker)
            .is_some_and(|owner| owner.vanilla_base == class && owner.default_known())
            && !self.unknown_block_state_definitions.contains(marker)
            && self
                .block_state_properties
                .get(marker)
                .is_some_and(|states| {
                    states.len() == expected.len()
                        && expected.iter().all(|(name, field, values, default)| {
                            states
                                .get(*name)
                                .is_some_and(|info| info.field == *field && info.values == *values)
                                // One the constructor leaves alone has its first value.
                                && given
                                    .and_then(|given| given.get(*name))
                                    .map_or(values[0], String::as_str)
                                    == *default
                        })
                })
    }

    /// Why `block`, given a template by [`HostContext::retain_exact_kind`], may not be declared as
    /// it any more. `None` for every other block: its constructor was counted, and it has no
    /// settings to declare.
    pub(crate) fn exact_kind_omission(&self, block: &Value) -> Option<&'static str> {
        let class = jar_object::object_class(block)?;
        let row = self.block_property_builders.get(expect_ref(block)?)?;
        (handles(class) && row.contains_key(TEMPLATE) && !self.is_retained_exact_kind(block))
            .then_some(UNPROVEN)
    }

    /// What the declaration of `block`, one of the five, leaves out beside its settings.
    ///
    /// `FenceBlock.connectsTo` and `IronBarsBlock.attachsTo` (javap) also ask
    /// `Block.isExceptionForConnection`, and the first `FenceGateBlock.connectsToDirection`.
    /// Sunrise runs the engine's own rules, whatever a Mixin made of them.
    pub(crate) fn declared_kind_omission(&self, block: &Value) -> Option<&'static str> {
        let class = jar_object::object_class(block)?;
        if !matches!(class, FENCE | BARS | PANE) {
            return None;
        }
        let none = |_: &str| false;
        let kept = self.game_method_untouched(
            BLOCK_CLASS,
            "isExceptionForConnection",
            &format!("({STATE_DESC})Z"),
            &none,
        ) && (class != FENCE
            || self.game_class_exact(FENCE)
                && self.game_method_untouched(
                    GATE,
                    "connectsToDirection",
                    &format!("({STATE_DESC}Lnet/minecraft/core/Direction;)Z"),
                    &none,
                ));
        (!kept).then_some(CONNECTIONS)
    }
}

/// The sounds of opening and closing a gate [`HostContext::retain_exact_kind`] kept, where they
/// are not the template's: its wood's (`FenceGateBlock.type`).
pub(crate) fn declare_gate_sounds(
    builder: &BuilderSettings,
    properties: &mut BTreeMap<String, String>,
) {
    let wood = builder.get(WOOD);
    if let Some((_, _, sounds)) = GATES
        .iter()
        .find(|(name, ..)| wood.is_some_and(|wood| wood == name))
        && *sounds != NETHER
    {
        for (key, sound) in GATE_SOUNDS.into_iter().zip(sounds) {
            properties.insert(key.to_owned(), (*sound).to_owned());
        }
    }
}

/// The declaration's keys for [`declare_gate_sounds`], as a content file spells them.
pub(crate) const GATE_SOUNDS: [&str; 2] = ["open_sound", "close_sound"];

impl HostContext<'_, '_> {
    /// Whether `mixin` on `target` is one of [`READ`] or [`doors::CULLING`], by content.
    ///
    /// The fence's has two handlers, on `connectsTo` and `isSameFence`: each answers false for the
    /// rope gate's or the rope fence's own state and does nothing else, which the registration
    /// counts ([`CONNECTIONS`]). Each handler of Farmer's Delight's on the gate takes the sound
    /// `fenceGateOpen()` or `fenceGateClose()` returned and gives it back unless `this` is a
    /// `RopeFenceGateBlock`, the mod's own subclass. All they reach is a `Supplier` of the mod's
    /// registry class: the summary follows that class's own initializer, which the mod's
    /// entrypoint runs with or without them.
    ///
    /// The accessor reads and stores the instance field `type`, which no other code of the jar
    /// does. `SnowFenceGateBlock.adjustSounds` alone calls it, from its own `useItemOn`,
    /// `useWithoutItem` and `updateShape`, and stores into the block of the state those were called
    /// with: itself.
    ///
    /// So an object of exactly `FenceGateBlock` keeps every answer. None of the three has a field,
    /// an initializer or an interface, runs in a constructor or the class's `<clinit>`, or names a
    /// builder.
    ///
    /// Two general rules see more in them than there is, so `HostContext::judge_block_hooks` and
    /// `HostContext::mixed_sources` ask here first. The initializer of the mod's registry class
    /// builds blocks, which register their own defaults: none is the block the handler runs on.
    /// The accessor's `@Mutable` is on an instance field, and no static of the class changes.
    pub(super) fn read_on(&self, target: &str, mixin: &str) -> bool {
        let is = |name: &str, hash: &str| {
            self.runtime
                .mixin_class(name)
                .is_some_and(|file| file.name == name && initializers::pinned(file, hash))
        };
        let door = (bases::DOOR, doors::CULLING.0, doors::CULLING.1);
        let read = READ.iter().chain([&door]).any(|&(class, name, hash)| {
            class == target
                && name == mixin
                && is(name, hash)
                && (name != GATE_TYPE || is(GATE_TYPE_USER.0, GATE_TYPE_USER.1))
        });
        #[cfg(test)]
        let read = read || stand_in::is(target, mixin, &is);
        read && !self.runtime.host.is_neoforge_game_classes()
            && self.runtime.host.mixin_unmapped(mixin)
    }

    /// Whether an object of exactly `class` keeps the builder it was handed and has vanilla's
    /// methods: no jar replaces the class or a vanilla class above it, and no selected Mixin
    /// changes a method of one. The joining of a fence may be changed: it is counted.
    fn exact_kind_kept(&self, class: &str, descriptor: &str) -> bool {
        const OTHERS: [&str; 3] = [
            bases::WATERLOGGABLE,
            bases::BUCKET_PICKUP,
            bases::LIQUID_CONTAINER,
        ];
        let host = &*self.runtime.host;
        let above: &[&str] = match class {
            CARPET => &[],
            BARS | FENCE => &[cross_collision::CLASS],
            PANE => &[BARS, cross_collision::CLASS, DYE],
            GATE => &[bases::HORIZONTAL, WOOD_TYPE],
            _ => return false,
        };
        !host.is_neoforge_game_classes()
            && host.subclass_settings_kept_except(class, descriptor, &|mixin| {
                self.read_on(class, mixin)
            })
            && !host.linked_classes.contains_key(class)
            && match class {
                // Handlers on `connectsTo` and `isSameFence`, and no other member.
                FENCE => self.state_mixins_verified(FENCE),
                GATE => host.game_class_exact_except(GATE, &|mixin| self.read_on(GATE, mixin)),
                _ => host.game_class_exact(class),
            }
            && above
                .iter()
                .chain(if class == CARPET || class == GATE {
                    &[][..]
                } else {
                    &OTHERS[..]
                })
                .all(|class| {
                    !host.linked_classes.contains_key(class) && host.game_class_exact(class)
                })
            && (class != GATE
                || host.game_builder_exact(&MethodRef {
                    owner: BLOCK_PROPERTIES_CLASS.into(),
                    name: "sound".into(),
                    descriptor: format!(
                        "(Lnet/minecraft/world/level/block/SoundType;){BLOCK_PROPERTIES_DESC}"
                    ),
                }))
    }

    /// Keep the settings of a direct `new` of one of the five classes on the block, once
    /// [`BlockDeclaration::finish`] has recorded its states. `constant` names the vanilla
    /// `WoodType` or `DyeColor` the JVM proved the first argument to be. `true` when they were kept.
    ///
    /// Nothing is answered here: the constructor's own route counts it or not
    /// ([`StdHost::template_block_built`]). A block with its own collision, speed, jump or random
    /// ticks is not kept: no declaration says so.
    pub fn retain_exact_kind(
        &mut self,
        ctor: &MethodRef,
        block: &Value,
        args: &[Value],
        constant: Option<&str>,
    ) -> bool {
        let Value::Host(handle) = block else {
            return false;
        };
        let class = ctor.owner.as_str();
        let Some(marker) = java_block(handle) else {
            return false;
        };
        if jar_object::key_class(marker) != Some(class)
            || !constructor(ctor)
            || !declaration_constructor(ctor, args)
            || !self.exact_kind_kept(class, &ctor.descriptor)
        {
            return false;
        }
        let Some((id, lends)) = template(class, constant) else {
            return false;
        };
        let host = &mut self.runtime.host;
        let Some(builder) = args.get(properties_argument(ctor)).and_then(expect_ref) else {
            return false;
        };
        let Some(mut settings) = host
            .block_property_builders
            .get(builder)
            .filter(|row| row.id().is_some() && plain_behaviour(row))
            .cloned()
        else {
            return false;
        };
        if !host.exact_kind_states(class, marker)
            || host.block_property_builders.contains_key(marker)
            || !has_builder_row_room(&host.block_property_builders, marker)
        {
            return false;
        }
        let row = std::sync::Arc::make_mut(&mut settings);
        if !row.insert(TEMPLATE.into(), id)
            || class == GATE
                && constant.is_none_or(|wood| !row.insert(WOOD.into(), wood.to_owned()))
        {
            return false;
        }
        if class == FENCE {
            row.clear_uncarried(uncarried::block_setting("forceSolidOn"));
        }
        if class == GATE {
            // The type's sound replaced the builder's, and it is the template's.
            row.clear_uncarried(uncarried::OPAQUE_SOUND_TYPE);
            row.gameplay.sound = wood_sound(constant);
        }
        for setting in lends {
            super::lend(row, setting);
        }
        host.block_property_builders
            .insert(marker.to_owned(), settings);
        if class == GATE
            && let Some(live) = builder_row_mut(&mut host.block_property_builders, builder)
        {
            // A later block or copy of the same builder has that sound too.
            live.mark_uncarried(uncarried::OPAQUE_SOUND_TYPE);
            live.gameplay.sound = wood_sound(constant);
        }
        if let Some(owner) = host.jvm_block_owners.get_mut(marker) {
            owner.class_proven = true;
        }
        true
    }
}

/// A Mixin compiled by a test, treated as one of [`READ`] on this thread: the real ones are no
/// part of the repository.
#[cfg(test)]
pub(super) mod stand_in {
    use std::cell::RefCell;
    thread_local! { static READ: RefCell<Option<[String; 3]>> = const { RefCell::new(None) }; }

    pub(super) fn is(target: &str, mixin: &str, pinned: &dyn Fn(&str, &str) -> bool) -> bool {
        READ.with_borrow(|read| {
            read.as_ref().is_some_and(|[class, name, hash]| {
                class == target && name == mixin && pinned(name, hash)
            })
        })
    }

    /// Run `f` with `[target, name, sha256]` read.
    pub(in crate::runtime::hotspot_api::blocks) fn with<T>(
        read: Option<[String; 3]>,
        f: impl FnOnce() -> T,
    ) -> T {
        READ.set(read);
        let answer = f();
        READ.set(None);
        answer
    }
}

/// The gate of `wood`, whose sounds are the type's.
fn wood_sound(wood: Option<&str>) -> Option<&'static str> {
    GATES
        .iter()
        .find(|(name, ..)| Some(*name) == wood)
        .map(|&(_, id, _)| id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::block_gameplay::beside_defaults;
    use crate::runtime::{GameMixins, Selection, host_ids, host_registry};

    const REGISTRY: &str = "minecraft:block";

    type Chain<'a> = &'a [(&'a str, &'a str, Vec<Value>)];

    /// Class, the constant its constructor is handed first, template, and the properties its
    /// constructor sets to false.
    type Kind = (
        &'static str,
        Option<&'static str>,
        &'static str,
        &'static [&'static str],
    );
    const KINDS: [Kind; 5] = [
        (CARPET, None, "minecraft:moss_carpet", &[]),
        (BARS, None, "minecraft:glass_pane", JOINS),
        (
            PANE,
            Some("LIGHT_BLUE"),
            "minecraft:light_blue_stained_glass_pane",
            JOINS,
        ),
        (FENCE, None, "minecraft:crimson_fence", JOINS),
        (
            GATE,
            Some("CHERRY"),
            "minecraft:crimson_fence_gate",
            &["open", "powered", "in_wall"],
        ),
    ];
    const JOINS: &[&str] = &["north", "east", "west", "south", "waterlogged"];

    fn member(owner: &str, name: &str, descriptor: &str) -> MethodRef {
        MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        }
    }

    fn object(key: &str) -> Value {
        Value::Host(HostRef::new(HostKind::JarObject, key))
    }

    fn session(host: StdHost) -> HostSession {
        HostSession::new(
            NativeJar::default(),
            host,
            std::sync::Arc::new(Routes::default()),
        )
    }

    fn marker(class: &str) -> String {
        format!("{class}#07")
    }

    /// `ofLegacyCopy(stone)` with its id, then `chain`.
    fn builder(host: &mut StdHost, chain: Chain<'_>) -> Value {
        let setter = |name: &str, params: &str| {
            member(
                BLOCK_PROPERTIES_CLASS,
                name,
                &format!("({params}){BLOCK_PROPERTIES_DESC}"),
            )
        };
        let source = crate::runtime::game_object::server_value("game/block/minecraft:stone".into());
        let copy = setter(
            "ofLegacyCopy",
            "Lnet/minecraft/world/level/block/state/BlockBehaviour;",
        );
        let builder = host.invoke(&copy, &[source]).unwrap();
        let id = host_ids::resource_key_named(REGISTRY, "demo:kind");
        host.invoke_instance(
            &setter("setId", "Lnet/minecraft/resources/ResourceKey;"),
            &builder,
            &[id],
        )
        .unwrap();
        for (name, params, args) in chain {
            host.invoke_instance(&setter(name, params), &builder, args)
                .unwrap();
        }
        builder
    }

    fn arguments(class: &str, builder: &Value) -> (MethodRef, Vec<Value>) {
        let (descriptor, first) = match class {
            PANE => (bases::DYED_CTOR, Some(DYE)),
            GATE => (bases::FENCE_GATE_CTOR, Some(WOOD_TYPE)),
            _ => (PROPS_CTOR, None),
        };
        (
            member(class, "<init>", descriptor),
            first
                .map(|class| object(&format!("{class}#02")))
                .into_iter()
                .chain([builder.clone()])
                .collect(),
        )
    }

    /// What the bridge does with `new {class}(.., builder)`: record the states, keep the settings,
    /// then dispatch the constructor. Whether the settings were kept.
    fn construct(
        ctx: &mut HostContext<'_, '_>,
        hooks: BlockHooks,
        (class, constant): (&str, Option<&str>),
        builder: &Value,
    ) -> bool {
        let (ctor, args) = arguments(class, builder);
        let block = object(&marker(class));
        assert!(template_constructor(&ctor, &block));
        let kept = ctx
            .block_declaration(hooks, &ctor, &block, &args)
            .is_some_and(|plan| {
                let values: Vec<_> = plan
                    .fields()
                    .iter()
                    .map(|source| match source {
                        PropertySource::Captured(value) => value.clone(),
                        _ => panic!("{class}: not a captured property"),
                    })
                    .collect();
                plan.finish(ctx.runtime.host, &values)
                    && ctx.retain_exact_kind(&ctor, &block, &args, constant)
            });
        ctx.runtime
            .host
            .invoke_instance(&ctor, &block, &args)
            .unwrap();
        kept
    }

    fn register(host: &mut StdHost, road: &str, marker: &str) -> Option<RegistryDeclaration> {
        let result = match road {
            "registerForHolder" => "Lnet/minecraft/core/Holder$Reference;",
            _ => "Ljava/lang/Object;",
        };
        let call = member(
            "net/minecraft/core/Registry",
            road,
            &format!(
                "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/ResourceKey;Ljava/lang/Object;){result}"
            ),
        );
        let args = [
            host_registry::registry(REGISTRY),
            host_ids::resource_key_named(REGISTRY, "demo:kind"),
            object(marker),
        ];
        host.invoke(&call, &args).unwrap();
        host.registrations.last().unwrap().declaration.clone()
    }

    fn counts(host: &StdHost) -> BTreeMap<String, usize> {
        host.unknown_host_calls().into_iter().collect()
    }

    fn omitted(setting: &str) -> &'static str {
        let bit = uncarried::block_setting(setting);
        assert_ne!(bit, 0, "{setting}");
        uncarried::BLOCK_KEYS[bit.trailing_zeros() as usize].1
    }

    fn once(keys: &[&str]) -> BTreeMap<String, usize> {
        keys.iter().map(|key| ((*key).to_owned(), 1)).collect()
    }

    /// What the registration counts of any block of `class`: the engine goes by its id
    /// (`block_names.rs`). A gate listed in the tag has none.
    fn by_name(class: &str) -> &'static [&'static str] {
        match class {
            FENCE => &[crate::runtime::block_names::FENCE],
            BARS | PANE => &[crate::runtime::block_names::PANE],
            _ => &[],
        }
    }

    /// Whether the constructor of `class` is among `counts`, under whichever text the host gives.
    fn constructor_counted(counts: &BTreeMap<String, usize>, class: &str) -> bool {
        counts
            .keys()
            .any(|key| key.starts_with(&format!("{class}#<init>")))
    }

    #[test]
    fn each_template_is_a_block_of_the_class_with_the_pinned_states() {
        for (class, constant, id, _) in KINDS {
            assert_eq!(template(class, constant).unwrap().0, id);
            assert_eq!(template_class(id), Some(class));
            if class != FENCE {
                let base = bases::base(class).unwrap();
                let fields: Vec<_> = states(class).unwrap().iter().map(|row| row.1).collect();
                assert_eq!(fields, base.properties, "{class}");
            }
        }
        for dye in DYES {
            let id = template(PANE, Some(dye)).unwrap().0;
            assert_eq!(template_class(&id), Some(PANE), "{dye}");
        }
        for (wood, id, _) in GATES {
            assert_eq!(template(GATE, Some(wood)).unwrap().0, CRIMSON_GATE);
            assert_eq!(template_class(id), Some(GATE), "{wood}");
        }
        for unknown in [None, Some("MAPLE"), Some("light_blue")] {
            assert!(template(PANE, unknown).is_none());
            assert!(template(GATE, unknown).is_none());
        }
    }

    #[test]
    fn an_exact_kind_declares_its_template_and_its_constructor_is_not_counted() {
        for (class, constant, id, defaults) in KINDS {
            for road in ["register", "registerForHolder"] {
                let mut session = session(StdHost::new());
                let mut ctx = session.enter();
                let builder = builder(ctx.runtime.host, &[]);
                ctx.runtime.host.list_in_tags("demo:kind");
                let hooks = BlockHooks::default();
                assert!(
                    construct(&mut ctx, hooks, (class, constant), &builder),
                    "{class}"
                );
                let host = &mut *ctx.runtime.host;
                assert_eq!(counts(host), BTreeMap::new(), "{class}");
                let Some(RegistryDeclaration::Block {
                    template,
                    properties,
                    ..
                }) = register(host, road, &marker(class))
                else {
                    panic!("{class}: no declaration")
                };
                assert_eq!(template, id);
                let mut rows = vec![
                    ("explosion_resistance", "6"),
                    ("friction", "0.6"),
                    ("hardness", "1.5"),
                    ("instrument", "BASEDRUM"),
                    ("map_color", "11"),
                    ("occludes", "true"),
                    ("requires_tool", "true"),
                ];
                // A gate has its wood's sound, whatever the builder said.
                if class == GATE {
                    rows.push(("sounds", "minecraft:cherry_fence_gate"));
                    rows.extend(GATE_SOUNDS.into_iter().zip(CHERRY));
                } else {
                    rows.push(("sounds", "minecraft:stone"));
                }
                let defaults: Vec<_> = defaults
                    .iter()
                    .map(|name| format!("default_state:{name}"))
                    .collect();
                rows.extend(defaults.iter().map(|name| (name.as_str(), "false")));
                if class == GATE {
                    // Its constructor leaves the facing at the property's first value.
                    rows.push(("default_state:facing", "north"));
                }
                assert_eq!(properties, beside_defaults(rows), "{class}");
                // No fence state needs the flag, an open gate does.
                let left_out: &[&str] = if class == GATE {
                    &[omitted("forceSolidOn")]
                } else {
                    by_name(class)
                };
                assert_eq!(counts(host), once(left_out), "{class} {road}");
            }
        }
    }

    /// An open gate is solid only by the flag: one that asked for it has the template's. A copy of
    /// either block reads the builder, and a full block's template has no such flag.
    #[test]
    fn a_solid_flag_the_builder_forced_is_the_templates_own() {
        const SOLID: &[(&str, &str, Vec<Value>)] = &[("forceSolidOn", "", vec![])];
        for (class, constant, id, _) in KINDS
            .into_iter()
            .filter(|row| [FENCE, GATE].contains(&row.0))
        {
            let mut session = session(StdHost::new());
            let mut ctx = session.enter();
            let builder = builder(ctx.runtime.host, SOLID);
            ctx.runtime.host.list_in_tags("demo:kind");
            assert!(construct(
                &mut ctx,
                BlockHooks::default(),
                (class, constant),
                &builder
            ));
            let host = &mut *ctx.runtime.host;
            assert!(matches!(
                register(host, "register", &marker(class)),
                Some(RegistryDeclaration::Block { template, .. }) if template == id
            ));
            assert_eq!(counts(host), once(by_name(class)), "{class}");
            let copy = host
                .invoke(
                    &member(
                        crate::runtime::BLOCK_PROPERTIES_CLASS,
                        "ofFullCopy",
                        &format!(
                            "(L{};){}",
                            crate::runtime::block_map_color::BEHAVIOUR,
                            crate::runtime::BLOCK_PROPERTIES_DESC
                        ),
                    ),
                    &[object(&marker(class))],
                )
                .unwrap();
            let row = &host.block_property_builders[expect_ref(&copy).unwrap()];
            assert_ne!(
                row.uncarried() & uncarried::block_setting("forceSolidOn"),
                0,
                "{class}"
            );
        }
    }

    /// Never a declaration for what the template would not show.
    #[test]
    fn a_kind_that_is_not_proven_keeps_its_count_and_declares_nothing() {
        let unsettled = GameMixins::Pending;
        for (class, constant, ..) in KINDS {
            let refuse = |mixins: Option<GameMixins>, hooks, constant, chain: Chain<'_>, why| {
                let mut session = session(StdHost::new());
                let mut ctx = session.enter();
                let builder = builder(ctx.runtime.host, chain);
                if let Some(mixins) = mixins {
                    ctx.runtime.host.install_game_mixins(mixins);
                }
                assert!(
                    !construct(&mut ctx, hooks, (class, constant), &builder),
                    "{class} {why}"
                );
                let host = &mut *ctx.runtime.host;
                assert!(
                    constructor_counted(&counts(host), class),
                    "{class} {why}: {:?}",
                    counts(host)
                );
                assert_eq!(register(host, "register", &marker(class)), None, "{why}");
            };
            let plain = BlockHooks::default;
            refuse(Some(unsettled.clone()), plain(), constant, &[], "unsettled");
            let hooked = BlockHooks {
                register: true,
                ..plain()
            };
            refuse(None, hooked, constant, &[], "a hook on the default");
            for (name, params, args) in [
                ("noCollision", "", vec![]),
                ("randomTicks", "", vec![]),
                ("speedFactor", "F", vec![Value::Float(0.4)]),
                ("jumpFactor", "F", vec![Value::Float(0.5)]),
            ] {
                refuse(None, plain(), constant, &[(name, params, args)], name);
            }
            if constant.is_some() {
                refuse(None, plain(), None, &[], "a type of the mod's own");
            }
        }
    }

    #[test]
    fn a_subclass_keeps_nothing() {
        for (class, constant, ..) in KINDS {
            let mut session = session(StdHost::new());
            let mut ctx = session.enter();
            let builder = builder(ctx.runtime.host, &[]);
            let hooks = BlockHooks::default();
            assert!(construct(&mut ctx, hooks, (class, constant), &builder));
            // The same states under the name of a mod's class.
            let own = "demo/OwnKind#07";
            let host = &mut *ctx.runtime.host;
            let from = marker(class);
            let copy = host.block_state_properties[&from].clone();
            host.block_state_properties.insert(own.into(), copy);
            if let Some(copy) = host.block_default_states.get(&from).cloned() {
                host.block_default_states.insert(own.into(), copy);
            }
            let mut owner = host.jvm_block_owners[&from].clone();
            owner.block = HostRef::new(HostKind::JarObject, own);
            host.jvm_block_owners.insert(own.into(), owner);
            let (ctor, args) = arguments(class, &builder);
            assert!(!template_constructor(&ctor, &object(own)));
            assert!(!ctx.retain_exact_kind(&ctor, &object(own), &args, constant));
            assert!(!ctx.runtime.host.is_retained_exact_kind(&object(own)));
            // Text that spells the key is no object.
            assert!(
                !ctx.runtime
                    .host
                    .is_retained_exact_kind(&Value::Ref(Some(from)))
            );
        }
    }

    /// What changes after the constructor ran is read at the registration.
    #[test]
    fn a_later_change_of_the_states_withholds_the_declaration() {
        for (class, constant, ..) in KINDS {
            let mut session = session(StdHost::new());
            let mut ctx = session.enter();
            let builder = builder(ctx.runtime.host, &[]);
            let hooks = BlockHooks::default();
            assert!(construct(&mut ctx, hooks, (class, constant), &builder));
            let host = &mut *ctx.runtime.host;
            let own = Value::Host(host.jvm_block_owners[&marker(class)].block.clone());
            host.forget_default(&own);
            assert!(!host.is_retained_exact_kind(&object(&marker(class))));
            assert_eq!(register(host, "register", &marker(class)), None, "{class}");
            assert_eq!(counts(host), once(&[UNPROVEN]), "{class}");
        }
    }

    /// The gate's constructor writes its wood's sound to the builder it was handed, so the next
    /// block of that builder has it. The fence's writes nothing.
    #[test]
    fn a_gate_leaves_its_sound_on_the_builder() {
        let given = |class, constant| {
            let mut session = session(StdHost::new());
            let mut ctx = session.enter();
            let builder = builder(ctx.runtime.host, &[]);
            let hooks = BlockHooks::default();
            construct(&mut ctx, hooks, (class, constant), &builder);
            let marker = expect_ref(&builder).unwrap();
            let row = &ctx.runtime.host.block_property_builders[marker];
            row.gameplay.sound
        };
        assert_eq!(given(GATE, Some("CHERRY")), wood_sound(Some("CHERRY")));
        assert_eq!(given(FENCE, None), Some("minecraft:stone"));
        // An unknown wood: the constructor is counted, and so is the sound.
        assert_eq!(given(GATE, None), None);
    }

    /// Mixins on what the joining asks are counted beside the declaration. On the class itself
    /// they withhold it.
    #[test]
    fn a_mixin_on_the_joining_is_counted_and_one_on_the_class_withholds() {
        const FILES: &[(&str, &str)] = &[
            (
                "net/minecraft/world/level/block/Block.java",
                "package net.minecraft.world.level.block; public class Block {}",
            ),
            (
                "net/minecraft/world/level/block/FenceGateBlock.java",
                "package net.minecraft.world.level.block; public class FenceGateBlock {}",
            ),
            (
                "demo/Joining.java",
                r#"package demo;
                @org.spongepowered.asm.mixin.Mixin(net.minecraft.world.level.block.Block.class)
                abstract class Joining {
                    @org.spongepowered.asm.mixin.injection.Inject(method = "isExceptionForConnection",
                        at = @org.spongepowered.asm.mixin.injection.At("HEAD"), cancellable = true)
                    private static void h(org.spongepowered.asm.mixin.injection.callback.CallbackInfo ci) {}
                }"#,
            ),
            (
                "demo/Opening.java",
                r#"package demo;
                @org.spongepowered.asm.mixin.Mixin(net.minecraft.world.level.block.FenceGateBlock.class)
                abstract class Opening {
                    @org.spongepowered.asm.mixin.injection.Inject(method = "useWithoutItem",
                        at = @org.spongepowered.asm.mixin.injection.At("HEAD"), cancellable = true)
                    private void h(org.spongepowered.asm.mixin.injection.callback.CallbackInfo ci) {}
                }"#,
            ),
        ];
        let Some(classes) = crate::runtime::mixin_handlers::testing::javac("exact-kinds", FILES) else {
            return;
        };
        let classes: BTreeMap<String, ClassFile> = classes
            .into_iter()
            .map(|(name, bytes)| (name, ClassFile::parse(&bytes).unwrap()))
            .collect();
        let selected = |mixin: &str, target: &str| {
            let rows = [(mixin.to_owned(), [target.to_owned()].into())].into();
            // A reviewed Mixin's name on other content.
            let selection = Selection::build(&rows, vec![], &|name| {
                classes.get(if READ.iter().any(|(_, read, _)| *read == name) {
                    "demo/Opening"
                } else {
                    name
                })
            });
            GameMixins::Selected(selection.into())
        };
        for (class, constant, ..) in KINDS {
            let mut session = session(StdHost::new());
            let mut ctx = session.enter();
            let builder = builder(ctx.runtime.host, &[]);
            let hooks = BlockHooks::default();
            assert!(construct(&mut ctx, hooks, (class, constant), &builder));
            let host = &mut *ctx.runtime.host;
            host.install_game_mixins(selected("demo/Joining", BLOCK_CLASS));
            register(host, "register", &marker(class));
            assert_eq!(
                counts(host).contains_key(CONNECTIONS),
                matches!(class, BARS | PANE | FENCE),
                "{class}: {:?}",
                counts(host)
            );
        }
        // The fence's own name on a handler of another method.
        for (class, mixin, _) in READ.into_iter().chain([(GATE, "demo/Opening", "")]) {
            let mut session = session(StdHost::new());
            let mut ctx = session.enter();
            let builder = builder(ctx.runtime.host, &[]);
            ctx.runtime.host.install_game_mixins(selected(mixin, class));
            let hooks = BlockHooks::default();
            let wood = (class == GATE).then_some("OAK");
            let kept = construct(&mut ctx, hooks, (class, wood), &builder);
            assert!(!kept, "{mixin}");
            assert!(constructor_counted(&counts(ctx.runtime.host), class));
        }
    }
}

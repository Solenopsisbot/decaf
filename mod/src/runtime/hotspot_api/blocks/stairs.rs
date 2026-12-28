//! What a block built by 26.3 `new StairBlock(BlockState, Properties)` declares.
//!
//! The constructor (javap) is `super(properties)` (0..2), then `registerDefaultState` of the
//! default [`bases`] pins (5..65), then `base = state.getBlock()` and `baseState = state`
//! (68..78). It writes no builder field. So such a block has its builder's settings, the four
//! stair properties and the default `facing=north, half=bottom, shape=straight,
//! waterlogged=false`.
//!
//! One getter does not read the builder: `getExplosionResistance` (0..7) asks `base`. The
//! builder's resistance is therefore the stair's only when it is the base block's. That is taken
//! as proved when the builder is a known copy of that very block ([`CopiedFrom`]) and still has
//! its resistance. Every vanilla stair, and each of Puzzles Lib's, is built that way.
//!
//! The constructor is counted by its ordinary route unless the block's record is the whole of what
//! it did ([`StdHost::template_block_built`]). Once its state definition is proved,
//! [`HostContext::retain_stair`] keeps the builder's settings on the block,
//! which is what lets its registration declare it.
//!
//! Only an object of exactly `StairBlock` takes the template, a vanilla block of that very class.
//! The template supplies the shapes, the placement, the corners, the water and all four
//! properties. Sunrise refuses a property declared twice, so the declaration names none of them.
//! A stair without this proof is counted ([`UNPROVEN`]) and has no declaration: the inferred
//! template of any other block is a full cube.
use super::*;
use crate::runtime::builder_settings::CopiedFrom;
use crate::runtime::holder_blocks::{BEHAVIOUR, plain_behaviour};

pub(crate) const CLASS: &str = bases::STAIR;
pub(crate) const CTOR: &str = bases::STAIR_CTOR;
const HALF: &str = "net/minecraft/world/level/block/state/properties/Half";
const SHAPE: &str = "net/minecraft/world/level/block/state/properties/StairsShape";
const TEMPLATE: &str = "__template";
/// `Blocks.STONE_STAIRS` (23527..23536): `registerLegacyStair(id, STONE)`, which is
/// `new StairBlock(STONE.defaultBlockState(),
/// ofLegacyCopy(STONE).isViewBlocking(NEAR_PLANE_INTERSECTS_OUTLINE))`.
const STONE_STAIRS: &str = "minecraft:stone_stairs";
const RESISTANCE: &str = "explosionResistance";

/// What the template's builder has beyond `of()` and no declaration sets back: `STONE`'s map color
/// and instrument, and `registerLegacyStair`'s view blocking.
const LENT: [&str; 3] = ["mapColor", "instrument", "isViewBlocking"];

/// The template's properties: name, `BlockStateProperties` field, values, default.
const TEMPLATE_STATES: [(&str, &str, &[&str], &str); 4] = [
    (
        "facing",
        "HORIZONTAL_FACING",
        &["north", "south", "west", "east"],
        "north",
    ),
    ("half", "HALF", &["top", "bottom"], "bottom"),
    (
        "shape",
        "STAIRS_SHAPE",
        &[
            "straight",
            "inner_left",
            "inner_right",
            "outer_left",
            "outer_right",
        ],
        "straight",
    ),
    ("waterlogged", "WATERLOGGED", &["true", "false"], "false"),
];

/// The stair may not have the states, the default, the methods or the resistance of a vanilla one.
pub(crate) const UNPROVEN: &str = "net/minecraft/core/Registry#register minecraft:block: the StairBlock is not known to have a vanilla stair's states and methods and a copy of its base block's settings";
/// Counted beside a declared stair: the template mirrors as vanilla does.
pub(crate) const MIRROR: &str = "net/minecraft/core/Registry#register minecraft:block: the declaration cannot carry a selected Mixin's StairBlock.mirror";

/// Whether `property` is already on the template `builder`'s block was given.
pub(crate) fn on_template(builder: &BuilderSettings, property: &str) -> bool {
    builder
        .get(TEMPLATE)
        .is_some_and(|given| given == STONE_STAIRS)
        && TEMPLATE_STATES.iter().any(|(name, ..)| *name == property)
}

impl StdHost {
    /// Whether a stair keeps the settings of the builder it was handed and acts as vanilla's: no
    /// jar replaces, and no selected Mixin changes a method of, `StairBlock`, its interfaces or
    /// the two enums of its own properties. A handler on `mirror` alone is let through and
    /// counted for each stair ([`MIRROR`]). What a Mixin does to `Block`'s and
    /// `BlockBehaviour`'s own gameplay methods is not asked, as for a plain block.
    pub(crate) fn stair_class_exact(&self) -> bool {
        self.subclass_settings_kept(CLASS, CTOR)
            && self.game_class_exact_beside(CLASS, "mirror")
            && [
                HALF,
                SHAPE,
                bases::WATERLOGGABLE,
                bases::BUCKET_PICKUP,
                bases::LIQUID_CONTAINER,
            ]
            .iter()
            .all(|class| !self.linked_classes.contains_key(class) && self.game_class_exact(class))
    }

    /// Whether `block` is a `StairBlock` itself and a selected Mixin handles its `mirror`.
    pub(crate) fn stair_mirror_hooked(&self, block: &Value) -> bool {
        jar_object::object_class(block) == Some(CLASS) && !self.game_class_exact(CLASS)
    }

    /// The block `state.getBlock()` answers, as a copy of it is recorded, and its
    /// `getExplosionResistance()`. Only for a mod's own `Block` with kept settings, and for a
    /// vanilla block a copy of which is known.
    fn stair_base(&self, state: &Value) -> Option<(CopiedFrom, String)> {
        let Value::Host(handle) = state else {
            return None;
        };
        let resistance = |text: Option<&str>| text.unwrap_or("0").to_owned();
        if handle.kind() == HostKind::GameRegistryObject {
            let id = handle
                .key()
                .strip_prefix(crate::runtime::server_values::DEFAULT_BLOCK_STATE)
                .filter(|_| handle.canonical())?;
            let block = crate::runtime::game_object::server_value(format!("game/block/{id}"));
            let source = self.vanilla_copy_source(&block)?;
            // Neither `RotatedPillarBlock` nor `NetherrackBlock` overrides the getter (javap -p).
            if source.block_class().is_some_and(|(class, constructor)| {
                constructor != PROPS_CTOR || !self.builder_settings_kept(class)
            }) {
                return None;
            }
            return Some((source.copied_from(), resistance(source.setting(RESISTANCE))));
        }
        let Some(Value::Host(block)) = self.jvm_block_owner(handle) else {
            return None;
        };
        let marker = java_block(&block)?;
        let built = self.block_property_builders.get(marker)?;
        (jar_object::key_class(marker) == Some(BLOCK_CLASS)
            && self.jvm_block_owners.get(marker)?.vanilla_base == BLOCK_CLASS
            && !built.unknown(facet::EXPLOSION_RESISTANCE))
        .then(|| {
            (
                CopiedFrom::Jar(block.origin()),
                resistance(built.get(RESISTANCE).map(String::as_str)),
            )
        })
    }

    /// Whether `row` is a copy of `state`'s block and has that block's resistance. A resistance
    /// left unknown after the copy is the registration's to count.
    fn copies_stair_base(&self, state: &Value, row: &BuilderSettings) -> bool {
        self.stair_base(state).is_some_and(|(base, resistance)| {
            row.copied_from == Some(base)
                && (row.unknown(facet::EXPLOSION_RESISTANCE)
                    || row.get(RESISTANCE).map_or("0", String::as_str) == resistance)
        })
    }

    /// Whether the block's committed definition and its present default are the template's.
    fn stair_states_exact(&self, marker: &str) -> bool {
        self.jvm_block_owners
            .get(marker)
            .is_some_and(|owner| owner.vanilla_base == CLASS && owner.default_known())
            && !self.unknown_block_state_definitions.contains(marker)
            && self
                .block_state_properties
                .get(marker)
                .is_some_and(|states| {
                    states.len() == TEMPLATE_STATES.len()
                        && TEMPLATE_STATES.iter().all(|(name, field, values, _)| {
                            states
                                .get(*name)
                                .is_some_and(|info| info.field == *field && info.values == *values)
                        })
                })
            && self
                .block_default_states
                .get(marker)
                .is_some_and(|default| {
                    TEMPLATE_STATES.iter().all(|(name, _, _, value)| {
                        default.get(*name).is_some_and(|given| given == value)
                    })
                })
    }

    /// Why `block`, when it is a `StairBlock` itself, may not be declared as the template.
    /// `None` for every other block, and for a stair that may. Settings its record does not know
    /// are the caller's question.
    pub(crate) fn stair_omission(&self, block: &Value) -> Option<&'static str> {
        if jar_object::object_class(block) != Some(CLASS) {
            return None;
        }
        let kept = expect_ref(block)
            .filter(|marker| self.stair_states_exact(marker))
            .and_then(|marker| self.block_property_builders.get(marker))
            .filter(|row| row.get(TEMPLATE).is_some_and(|given| given == STONE_STAIRS));
        match kept {
            None => Some(UNPROVEN),
            Some(row) => (!plain_behaviour(row)).then_some(BEHAVIOUR),
        }
    }
}

impl HostContext<'_, '_> {
    /// Keep a stair's builder settings on the block, once [`BlockDeclaration::finish`] has
    /// recorded its states. `true` when they were kept.
    ///
    /// Nothing is answered here: the constructor's own route counts it or not
    /// ([`StdHost::template_block_built`]). The
    /// registration reads what the settings do not know, and counts it.
    pub fn retain_stair(&mut self, ctor: &MethodRef, block: &Value, args: &[Value]) -> bool {
        let Value::Host(handle) = block else {
            return false;
        };
        let Some(marker) = java_block(handle) else {
            return false;
        };
        if ctor.owner != CLASS
            || ctor.descriptor != CTOR
            || !declaration_constructor(ctor, args)
            || jar_object::key_class(marker) != Some(CLASS)
            || !self.runtime.host.stair_class_exact()
        {
            return false;
        }
        let [state, builder] = args else {
            return false;
        };
        let host = &mut self.runtime.host;
        if !host.stair_states_exact(marker) {
            return false;
        }
        let Some(mut settings) = expect_ref(builder)
            .and_then(|builder| host.block_property_builders.get(builder))
            .filter(|row| row.id().is_some() && host.copies_stair_base(state, row))
            .cloned()
        else {
            return false;
        };
        if host.block_property_builders.contains_key(marker)
            || !has_builder_row_room(&host.block_property_builders, marker)
        {
            return false;
        }
        let row = std::sync::Arc::make_mut(&mut settings);
        if !row.insert(TEMPLATE.into(), STONE_STAIRS.to_owned()) {
            return false;
        }
        // The template lends these whether or not this builder set the same.
        for setting in LENT {
            row.mark_uncarried(uncarried::block_setting(setting));
        }
        host.block_property_builders
            .insert(marker.to_owned(), settings);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::block_gameplay::beside_defaults;
    use crate::runtime::block_item_links::{BLOCK_PROPERTY, UNDECLARED_BLOCK};
    use crate::runtime::content::ContentDeclaration;
    use crate::runtime::{GameMixins, RegistryEntry, host_ids, host_registry};

    const BLOCK: &str = "minecraft:block";
    const STAIR: &str = "net/minecraft/world/level/block/StairBlock#07";
    const UNKNOWN: &str = "net/minecraft/core/Registry#register minecraft:block: BlockBehaviour$Properties settings the declaration carries are not known";

    type Chain<'a> = &'a [(&'a str, &'a str, Vec<Value>)];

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

    fn session() -> HostSession {
        HostSession::new(
            NativeJar::default(),
            StdHost::new(),
            std::sync::Arc::new(Routes::default()),
        )
    }

    /// A vanilla block and its default state.
    fn vanilla(id: &str) -> (Value, Value) {
        let value = |family: &str| {
            crate::runtime::game_object::server_value(format!("game/{family}/minecraft:{id}"))
        };
        (value("block"), value("default-block-state"))
    }

    /// `ofLegacyCopy(source)` or `of()`, then `setId(demo:stair)` and `chain`.
    fn builder(host: &mut StdHost, source: Option<&Value>, chain: Chain<'_>) -> Value {
        let setter = |name: &str, params: &str| {
            member(
                BLOCK_PROPERTIES_CLASS,
                name,
                &format!("({params}){BLOCK_PROPERTIES_DESC}"),
            )
        };
        let (factory, params) = match source {
            Some(_) => (
                "ofLegacyCopy",
                "Lnet/minecraft/world/level/block/state/BlockBehaviour;",
            ),
            None => ("of", ""),
        };
        let args: Vec<_> = source.into_iter().cloned().collect();
        let builder = Host::invoke(host, &setter(factory, params), &args).unwrap();
        let id = host_ids::resource_key_named(BLOCK, "demo:stair");
        Host::invoke_instance(
            host,
            &setter("setId", "Lnet/minecraft/resources/ResourceKey;"),
            &builder,
            &[id],
        )
        .unwrap();
        for (name, params, args) in chain {
            Host::invoke_instance(host, &setter(name, params), &builder, args).unwrap();
        }
        builder
    }

    /// Stoneworks' base: `new Block(ofLegacyCopy(source))`, committed, and its default state.
    fn plain(ctx: &mut HostContext<'_, '_>, serial: &str, source: &Value) -> (Value, Value) {
        let ctor = member(BLOCK_CLASS, "<init>", PROPS_CTOR);
        let block = object(&format!("{BLOCK_CLASS}#{serial}"));
        let args = [builder(ctx.runtime.host, Some(source), &[])];
        Host::invoke_instance(ctx.runtime.host, &ctor, &block, &args).unwrap();
        let plan = ctx
            .block_declaration(BlockHooks::default(), &ctor, &block, &args)
            .unwrap();
        assert!(plan.finish(ctx.runtime.host, &[]));
        let get = member(BLOCK_CLASS, "defaultBlockState", &format!("(){STATE_DESC}"));
        let state = ctx.runtime.host.jvm_block_call(&get, &block, &[]);
        (block, state.unwrap().unwrap())
    }

    /// What the bridge does after `new StairBlock(state, builder)` ran: record the states, then
    /// keep the settings. Whether they were kept.
    fn construct(
        ctx: &mut HostContext<'_, '_>,
        hooks: BlockHooks,
        state: &Value,
        builder: &Value,
    ) -> bool {
        let ctor = member(CLASS, "<init>", CTOR);
        let block = object(STAIR);
        let args = [state.clone(), builder.clone()];
        let Some(plan) = ctx.block_declaration(hooks, &ctor, &block, &args) else {
            return false;
        };
        let values: Vec<_> = plan
            .fields()
            .iter()
            .map(|source| match source {
                PropertySource::Captured(value) => value.clone(),
                _ => panic!("a stair's properties are captured"),
            })
            .collect();
        assert!(plan.finish(ctx.runtime.host, &values));
        ctx.retain_stair(&ctor, &block, &args)
    }

    /// Register `marker` as `demo:stair` by `Registry.{name}`: its row's declaration.
    fn register(host: &mut StdHost, name: &str, marker: &str) -> Option<RegistryDeclaration> {
        let result = match name {
            "registerForHolder" => "Lnet/minecraft/core/Holder$Reference;",
            _ => "Ljava/lang/Object;",
        };
        let method = member(
            "net/minecraft/core/Registry",
            name,
            &format!(
                "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/ResourceKey;Ljava/lang/Object;){result}"
            ),
        );
        let args = [
            host_registry::registry(BLOCK),
            host_ids::resource_key_named(BLOCK, "demo:stair"),
            object(marker),
        ];
        Host::invoke(host, &method, &args).unwrap();
        let row = host.registrations.last().unwrap();
        assert_eq!(
            (row.registry.as_str(), row.id.as_str()),
            (BLOCK, "demo:stair")
        );
        row.declaration.clone()
    }

    fn counts(host: &StdHost) -> BTreeMap<String, usize> {
        host.unknown_host_calls().into_iter().collect()
    }

    fn once(keys: &[&str]) -> BTreeMap<String, usize> {
        keys.iter().map(|key| ((*key).to_owned(), 1)).collect()
    }

    fn omitted(settings: &[&str]) -> BTreeMap<String, usize> {
        let keys: Vec<_> = settings
            .iter()
            .map(|setting| {
                let bit = uncarried::block_setting(setting);
                assert_ne!(bit, 0, "{setting}");
                uncarried::BLOCK_KEYS[bit.trailing_zeros() as usize].1
            })
            .collect();
        once(&keys)
    }

    /// Every setting the template would lend is written, and none of its properties is.
    fn assert_declared(
        declared: Option<RegistryDeclaration>,
        [hardness, resistance, color, sounds]: [&str; 4],
        case: &str,
    ) {
        let Some(RegistryDeclaration::Block {
            template,
            properties,
            ..
        }) = declared
        else {
            panic!("{case}: no declaration")
        };
        assert_eq!(template, STONE_STAIRS, "{case}");
        let expected = beside_defaults([
            ("default_state:facing", "north"),
            ("default_state:half", "bottom"),
            ("default_state:shape", "straight"),
            ("default_state:waterlogged", "false"),
            ("explosion_resistance", resistance),
            ("friction", "0.6"),
            ("hardness", hardness),
            ("instrument", "BASEDRUM"),
            ("map_color", color),
            ("occludes", "true"),
            ("requires_tool", "true"),
            ("sounds", sounds),
        ]);
        assert_eq!(properties, expected, "{case}");
    }

    #[test]
    fn the_template_is_a_stair_block_with_the_pinned_states() {
        assert_eq!(
            crate::runtime::vanilla_blocks::block_class(STONE_STAIRS),
            Some(CLASS)
        );
        let base = bases::base(CLASS).unwrap();
        assert_eq!(TEMPLATE_STATES.map(|(_, field, ..)| field), base.properties);
        assert_eq!(
            TEMPLATE_STATES.map(|(_, field, _, value)| (field, value)),
            base.default
        );
        let states: usize = TEMPLATE_STATES
            .iter()
            .map(|(_, _, values, _)| values.len())
            .product();
        assert_eq!(states, 80);
    }

    /// Puzzles Lib: `new StairBlock(base.defaultBlockState(), ofLegacyCopy(base).setId(key))`,
    /// then `registerForHolder`. The base is a vanilla block or Stoneworks' own copy of one.
    #[test]
    fn a_stair_copied_from_its_base_declares_the_stair_template() {
        for (source, settings) in [
            ("stone", ["1.5", "6", "11", "minecraft:stone"]),
            ("sandstone", ["0.8", "0.8", "2", "minecraft:stone"]),
            ("netherrack", ["0.4", "0.4", "35", "minecraft:netherrack"]),
            ("deepslate", ["3", "6", "59", "minecraft:deepslate"]),
        ] {
            for own in [false, true] {
                for road in ["registerForHolder", "register"] {
                    let case = format!("{source} own={own} {road}");
                    let mut session = session();
                    let mut ctx = session.enter();
                    let (mut base, mut state) = vanilla(source);
                    if own {
                        (base, state) = plain(&mut ctx, "05", &base);
                    }
                    let builder = builder(ctx.runtime.host, Some(&base), &[]);
                    assert!(
                        construct(&mut ctx, BlockHooks::default(), &state, &builder),
                        "{case}"
                    );
                    // Once only.
                    let ctor = member(CLASS, "<init>", CTOR);
                    assert!(!ctx.retain_stair(&ctor, &object(STAIR), &[state, builder]));
                    let host = &mut *ctx.runtime.host;
                    assert_eq!(host.unknown_host_call_count(), 0, "{case}");
                    let states: usize = host.block_state_properties[STAIR]
                        .values()
                        .map(|info| info.values.len())
                        .product();
                    assert_eq!(states, 80);
                    assert_declared(register(host, road, STAIR), settings, &case);
                    // The color and the instrument it would lend are stated, the predicate is not.
                    assert_eq!(counts(host), omitted(&["isViewBlocking"]), "{case}");
                }
            }
        }
    }

    /// `StairBlock.getExplosionResistance` is the base's. Any other setting is the builder's own.
    #[test]
    fn only_the_base_blocks_resistance_must_stay_the_copied_one() {
        for (setter, value, kept) in [
            ("destroyTime", 9.0, true),
            ("explosionResistance", 6.0, true),
            ("explosionResistance", 9.0, false),
            ("strength", 9.0, false),
        ] {
            let mut session = session();
            let mut ctx = session.enter();
            let (stone, state) = vanilla("stone");
            let chain: Chain<'_> = &[(setter, "F", vec![Value::Float(value)])];
            let builder = builder(ctx.runtime.host, Some(&stone), chain);
            let case = format!("{setter} {value}");
            assert_eq!(
                construct(&mut ctx, BlockHooks::default(), &state, &builder),
                kept,
                "{case}"
            );
            let host = &mut *ctx.runtime.host;
            let declared = register(host, "registerForHolder", STAIR);
            if kept {
                let hardness = if setter == "destroyTime" { "9" } else { "1.5" };
                assert_declared(declared, [hardness, "6", "11", "minecraft:stone"], &case);
            } else {
                assert_eq!(declared, None, "{case}");
                assert_eq!(counts(host), once(&[UNPROVEN]), "{case}");
            }
        }
    }

    /// Equal settings are no proof: the builder must be a copy of the very block of the state.
    #[test]
    fn a_stair_not_copied_from_its_base_is_counted_and_declares_nothing() {
        for case in [
            "granite",
            "of",
            "cobblestone",
            "twin",
            "own from stone",
            "stone from own",
            "null",
            "text",
        ] {
            let mut session = session();
            let mut ctx = session.enter();
            let (stone, stone_state) = vanilla("stone");
            let (own, own_state) = plain(&mut ctx, "05", &stone);
            let (source, state) = match case {
                "granite" => (Some(stone), vanilla("granite").1),
                "of" => (None, stone_state),
                "cobblestone" => {
                    let (block, state) = vanilla("cobblestone");
                    (Some(block), state)
                }
                "twin" => (Some(own), plain(&mut ctx, "06", &stone).1),
                "own from stone" => (Some(stone), own_state),
                "stone from own" => (Some(own), stone_state),
                "null" => (Some(stone), Value::Ref(None)),
                _ => (
                    Some(stone),
                    Value::Ref(Some("game/default-block-state/minecraft:stone".into())),
                ),
            };
            let builder = builder(ctx.runtime.host, source.as_ref(), &[]);
            assert!(
                !construct(&mut ctx, BlockHooks::default(), &state, &builder),
                "{case}"
            );
            let host = &mut *ctx.runtime.host;
            assert_eq!(register(host, "registerForHolder", STAIR), None, "{case}");
            assert_eq!(counts(host), once(&[UNPROVEN]), "{case}");
        }
    }

    #[test]
    fn unknown_or_uncarried_settings_are_counted_and_declare_nothing() {
        let (stone, state) = vanilla("stone");
        let chains: [Chain<'_>; 4] = [
            &[("noCollision", "", vec![])],
            &[("randomTicks", "", vec![])],
            &[("speedFactor", "F", vec![Value::Float(0.4)])],
            &[("jumpFactor", "F", vec![Value::Float(0.5)])],
        ];
        for chain in chains {
            let mut session = session();
            let mut ctx = session.enter();
            let builder = builder(ctx.runtime.host, Some(&stone), chain);
            assert!(construct(&mut ctx, BlockHooks::default(), &state, &builder));
            let host = &mut *ctx.runtime.host;
            assert_eq!(register(host, "registerForHolder", STAIR), None);
            assert_eq!(counts(host), once(&[BEHAVIOUR]), "{chain:?}");
        }
        for (unknown, reason) in [
            (facet::DESTROY_TIME, UNKNOWN),
            (facet::EXPLOSION_RESISTANCE, UNKNOWN),
            (facet::COLLISION, BEHAVIOUR),
        ] {
            let mut session = session();
            let mut ctx = session.enter();
            let builder = builder(ctx.runtime.host, Some(&stone), &[]);
            builder_row_mut(
                &mut ctx.runtime.host.block_property_builders,
                expect_ref(&builder).unwrap(),
            )
            .unwrap()
            .mark_unknown(unknown);
            assert!(construct(&mut ctx, BlockHooks::default(), &state, &builder));
            let host = &mut *ctx.runtime.host;
            assert_eq!(register(host, "registerForHolder", STAIR), None);
            assert_eq!(counts(host), once(&[reason]), "{unknown}");
        }
    }

    /// Never a cube: a stair whose states, default or class are not proven has no declaration.
    #[test]
    fn an_unproven_stair_is_counted_and_declares_nothing() {
        let (stone, state) = vanilla("stone");
        let register_hook = BlockHooks {
            register: true,
            ..Default::default()
        };
        let graph = BlockHooks {
            graph: true,
            ..Default::default()
        };
        for hooks in [register_hook, graph] {
            let mut session = session();
            let mut ctx = session.enter();
            let builder = builder(ctx.runtime.host, Some(&stone), &[]);
            assert!(!construct(&mut ctx, hooks.clone(), &state, &builder));
            let host = &mut *ctx.runtime.host;
            assert_eq!(register(host, "registerForHolder", STAIR), None);
            assert_eq!(counts(host), once(&[UNPROVEN]), "{hooks:?}");
        }
        // What changes after the constructor ran is read at the registration.
        let edits: [&dyn Fn(&mut StdHost); 4] = [
            &|host| {
                let own = Value::Host(host.jvm_block_owners[STAIR].block.clone());
                host.forget_default(&own);
            },
            &|host| {
                host.block_default_states
                    .get_mut(STAIR)
                    .unwrap()
                    .insert("half".into(), "top".into());
            },
            &|host| {
                host.block_state_properties
                    .get_mut(STAIR)
                    .unwrap()
                    .remove("shape");
            },
            &|host| {
                host.unknown_block_state_definitions.insert(STAIR.into());
            },
        ];
        for (index, edit) in edits.iter().enumerate() {
            let mut session = session();
            let mut ctx = session.enter();
            let builder = builder(ctx.runtime.host, Some(&stone), &[]);
            assert!(construct(&mut ctx, BlockHooks::default(), &state, &builder));
            let host = &mut *ctx.runtime.host;
            edit(host);
            assert_eq!(register(host, "registerForHolder", STAIR), None, "{index}");
            assert_eq!(counts(host), once(&[UNPROVEN]), "{index}");
        }
    }

    #[test]
    fn a_subclass_or_an_unsettled_selection_keeps_nothing() {
        let ctor = member(CLASS, "<init>", CTOR);
        let (stone, state) = vanilla("stone");
        for marker in ["demo/OwnStair#07", STAIR] {
            let mut session = session();
            let mut ctx = session.enter();
            let builder = builder(ctx.runtime.host, Some(&stone), &[]);
            assert!(construct(&mut ctx, BlockHooks::default(), &state, &builder));
            let host = &mut *ctx.runtime.host;
            // The same proven states under the other name.
            host.block_property_builders.remove(STAIR);
            if marker == STAIR {
                host.install_game_mixins(GameMixins::Pending);
            } else {
                let states = host.block_state_properties[STAIR].clone();
                let default = host.block_default_states[STAIR].clone();
                let mut owner = host.jvm_block_owners[STAIR].clone();
                owner.block = HostRef::new(HostKind::JarObject, marker);
                host.block_state_properties.insert(marker.into(), states);
                host.block_default_states.insert(marker.into(), default);
                host.jvm_block_owners.insert(marker.into(), owner);
            }
            assert!(!ctx.retain_stair(&ctor, &object(marker), &[state.clone(), builder]));
            let host = &*ctx.runtime.host;
            assert_eq!(host.inferred_declaration(BLOCK, &object(marker)), None);
        }
    }

    /// A selection that may handle `mirror` leaves the stair declared, with a count of its own.
    #[test]
    fn a_hooked_mirror_is_counted_beside_the_declaration() {
        let (stone, state) = vanilla("stone");
        let mut session = session();
        let mut ctx = session.enter();
        let builder = builder(ctx.runtime.host, Some(&stone), &[]);
        assert!(construct(&mut ctx, BlockHooks::default(), &state, &builder));
        let host = &mut *ctx.runtime.host;
        host.install_game_mixins(GameMixins::Pending);
        assert!(
            host.declare_holder_block("demo:stair", &object(STAIR))
                .is_some()
        );
        let mut expected = omitted(&LENT);
        expected.insert(MIRROR.to_owned(), 1);
        assert_eq!(counts(host), expected);
    }

    /// The item places the declared stair, and the stair names that item: both links or neither.
    #[test]
    fn a_declared_stair_and_its_item_name_each_other() {
        let (stone, state) = vanilla("stone");
        for (chain, declared) in [(&[][..], true), (&[("noCollision", "", vec![])][..], false)] {
            let mut session = session();
            let mut ctx = session.enter();
            let builder = builder(ctx.runtime.host, Some(&stone), chain);
            assert!(construct(&mut ctx, BlockHooks::default(), &state, &builder));
            let host = &mut *ctx.runtime.host;
            assert_eq!(
                register(host, "registerForHolder", STAIR).is_some(),
                declared
            );
            let item = "net/minecraft/world/item/BlockItem#09";
            host.note_block_item(item, &object(STAIR));
            host.inferred_declarations
                .insert("minecraft:item/demo:stair".into());
            host.registrations.push(RegistryEntry {
                registry: "minecraft:item".into(),
                id: "demo:stair".into(),
                value: object(item),
                declaration: Some(RegistryDeclaration::Item {
                    template: INFERRED_ITEM_TEMPLATE.to_owned(),
                    properties: BTreeMap::new(),
                }),
            });
            NativeJar::default().link_block_items(host);
            assert_eq!(counts(host).contains_key(UNDECLARED_BLOCK), !declared);
            let Some(RegistryDeclaration::Item { properties, .. }) =
                &host.registrations[1].declaration
            else {
                panic!("item declaration")
            };
            assert_eq!(
                properties.get(BLOCK_PROPERTY).map(String::as_str),
                declared.then_some("demo:stair")
            );
            let blocks: Vec<_> = crate::runtime::content::declarations(host.registrations())
                .into_iter()
                .filter_map(|row| match row {
                    ContentDeclaration::Block(block) => Some(block),
                    _ => None,
                })
                .collect();
            assert_eq!(blocks.len(), usize::from(declared));
            for block in blocks {
                assert_eq!(block.template, STONE_STAIRS);
                assert_eq!(block.block_item.as_deref(), Some("demo:stair"));
                assert!(!block.item);
                assert!(block.state_properties.is_empty());
            }
        }
    }
}

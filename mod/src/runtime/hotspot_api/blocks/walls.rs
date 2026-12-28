//! What a block built by 26.3 `new WallBlock(Properties)` declares.
//!
//! The constructor (javap) is `super(properties)` (0..2), then `registerDefaultState` of the
//! default [`bases`] pins (5..90), then two shape functions (99, 111). It writes no builder field,
//! and the class overrides none of the methods that read a copied setting. So such a block has its
//! builder's settings, the six wall properties and the default `up=true` with no side joined.
//!
//! The constructor is counted by its ordinary route unless the block's record is the whole of what
//! it did ([`StdHost::template_block_built`]). Once its state definition is proved,
//! [`HostContext::retain_wall`] keeps the builder's settings on the block,
//! which is what lets its registration declare it.
//!
//! Only an object of exactly `WallBlock` takes the template, a vanilla block of that very class.
//! The template supplies the shapes, the placement, the joining, the water and all six properties.
//! Sunrise refuses a property declared twice, so the declaration names none of them. A wall
//! without this proof is counted ([`UNPROVEN`]) and has no declaration: the inferred template of
//! any other block is a full cube.
//!
//! `WallBlock.connectsTo` joins another wall by the block tag `minecraft:walls`, never by its
//! class. A declaration has no key for a tag, so each declared wall counts [`TAG`]: without the
//! mod's own tag file on both sides, two such walls may meet with a gap.
use super::*;
use crate::runtime::holder_blocks::{BEHAVIOUR, plain_behaviour};

pub(crate) const CLASS: &str = bases::WALL;
const WALL_SIDE: &str = "net/minecraft/world/level/block/state/properties/WallSide";
const FENCE_GATE: &str = "net/minecraft/world/level/block/FenceGateBlock";
const TEMPLATE: &str = "__template";
/// `Blocks.STONE_BRICK_WALL`: `registerWall(id, STONE_BRICKS)`, which is
/// `new WallBlock(ofLegacyCopy(STONE_BRICKS).forceSolidOn())`.
const STONE_BRICK_WALL: &str = "minecraft:stone_brick_wall";

/// What the template's builder has beyond `of()` and no declaration sets back: `STONE_BRICKS`' map
/// color and instrument, and `registerWall`'s forced solidity.
const LENT: [&str; 3] = ["mapColor", "instrument", "forceSolidOn"];

const FLAG: &[&str] = &["true", "false"];
const SIDE: &[&str] = &["none", "low", "tall"];
/// The template's properties: name, `BlockStateProperties` field, values, default.
const TEMPLATE_STATES: [(&str, &str, &[&str], &str); 6] = [
    ("up", "UP", FLAG, "true"),
    ("north", "NORTH_WALL", SIDE, "none"),
    ("east", "EAST_WALL", SIDE, "none"),
    ("west", "WEST_WALL", SIDE, "none"),
    ("south", "SOUTH_WALL", SIDE, "none"),
    ("waterlogged", "WATERLOGGED", FLAG, "false"),
];

/// The wall may not have the states, the default or the methods of a vanilla one.
pub(crate) const UNPROVEN: &str = "net/minecraft/core/Registry#register minecraft:block: the WallBlock is not known to have a vanilla wall's states and methods";
/// Walls join each other by this tag, which no declaration carries.
pub(crate) const TAG: &str = "net/minecraft/core/Registry#register minecraft:block: the declaration cannot carry the wall's #minecraft:walls tag";
/// A selected Mixin may change an answer `WallBlock.connectsTo` asks another class for.
pub(crate) const CONNECTIONS: &str = "net/minecraft/core/Registry#register minecraft:block: a Mixin may change which blocks the declared wall connects to";

/// ModernFix 5.27.21's `perf.deduplicate_wall_shapes`, the only Mixin admitted on `WallBlock`.
const SHAPE_CACHE: &str =
    "org/embeddedt/modernfix/common/mixin/perf/deduplicate_wall_shapes/WallBlockMixin";
const SHAPE_CACHE_SHA256: &str = "2bef22c851bc6eb21fa81a3cdde7be2e57d5cf9f8c7d71eaf47297fd70f76d07";

/// Whether `property` is already on the template `builder`'s block was given.
pub(crate) fn on_template(builder: &BuilderSettings, property: &str) -> bool {
    builder
        .get(TEMPLATE)
        .is_some_and(|given| given == STONE_BRICK_WALL)
        && TEMPLATE_STATES.iter().any(|(name, ..)| *name == property)
}

impl StdHost {
    /// Whether a wall keeps the settings of the builder it was handed and acts as vanilla's: no
    /// jar replaces, and no selected Mixin but those `proven` names changes a method of,
    /// `WallBlock`; and none at all changes its interfaces or `WallSide`. What a Mixin does to
    /// `Block`'s and `BlockBehaviour`'s own gameplay methods is not asked, as for a plain block.
    pub(crate) fn wall_class_exact(&self, proven: &dyn Fn(&str) -> bool) -> bool {
        const OTHERS: [&str; 4] = [
            WALL_SIDE,
            bases::WATERLOGGABLE,
            bases::BUCKET_PICKUP,
            bases::LIQUID_CONTAINER,
        ];
        self.builder_settings_kept(CLASS)
            && !self.linked_classes.contains_key(CLASS)
            && self.game_class_exact_except(CLASS, proven)
            && OTHERS.iter().all(|class| {
                !self.linked_classes.contains_key(class) && self.game_class_exact(class)
            })
    }

    /// Whether the block's committed definition and its present default are the template's.
    fn wall_states_exact(&self, marker: &str) -> bool {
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

    /// Why `block`, when it is a `WallBlock` itself, may not be declared as the template.
    /// `None` for every other block, and for a wall that may. Settings its record does not know
    /// are the caller's question.
    pub(crate) fn wall_omission(&self, block: &Value) -> Option<&'static str> {
        if jar_object::object_class(block) != Some(CLASS) {
            return None;
        }
        let kept = expect_ref(block)
            .filter(|marker| self.wall_states_exact(marker))
            .and_then(|marker| self.block_property_builders.get(marker))
            .filter(|row| {
                row.get(TEMPLATE)
                    .is_some_and(|given| given == STONE_BRICK_WALL)
            });
        match kept {
            None => Some(UNPROVEN),
            Some(row) => (!plain_behaviour(row)).then_some(BEHAVIOUR),
        }
    }

    /// What the declaration of `block`, when it is a `WallBlock` itself, leaves out beside its
    /// builder's settings. Each is counted once per declared wall.
    ///
    /// `connectsTo` (javap) asks the tag, `Block.isExceptionForConnection` and
    /// `FenceGateBlock.connectsToDirection`. The template runs the engine's own rules for the last
    /// two, whatever a Mixin made of them.
    pub(crate) fn declared_wall_omissions(&self, block: &Value) -> Vec<&'static str> {
        if jar_object::object_class(block) != Some(CLASS) {
            return Vec::new();
        }
        let mut omissions = vec![TAG];
        if !self.game_method_exact(
            BLOCK_CLASS,
            "isExceptionForConnection",
            &format!("({STATE_DESC})Z"),
        ) || !self.game_method_exact(
            FENCE_GATE,
            "connectsToDirection",
            &format!("({STATE_DESC}Lnet/minecraft/core/Direction;)Z"),
        ) {
            omissions.push(CONNECTIONS);
        }
        omissions
    }
}

impl HostContext<'_, '_> {
    /// Whether `mixin` on `target` is the reviewed cache of wall shapes, by content.
    ///
    /// Its `<clinit>` makes four `ConcurrentHashMap`s for its own `@Unique` statics. Its four
    /// `@WrapOperation` handlers wrap `Block.column`, `Block.boxZ`, `Shapes.rotateHorizontal` and
    /// `Shapes.or` inside `makeShapes` and its lambda, and keep each result by all the call's
    /// arguments. Shapes compare by identity, so a hit is a result of the very same call. No
    /// state, default, setting or connection is touched.
    ///
    /// The bytes name their targets only while no refmap renames them
    /// ([`StdHost::mixin_unmapped`]). A config plugin is judged where a Mixin's own code is.
    pub(super) fn wall_shape_cache(&self, target: &str, mixin: &str) -> bool {
        target == CLASS
            && mixin == SHAPE_CACHE
            && !self.runtime.host.is_neoforge_game_classes()
            && self.runtime.mixin_class(mixin).is_some_and(|file| {
                file.name == SHAPE_CACHE && initializers::pinned(file, SHAPE_CACHE_SHA256)
            })
            && self.runtime.host.mixin_unmapped(mixin)
    }

    /// Keep a wall's builder settings on the block, once [`BlockDeclaration::finish`] has
    /// recorded its states. `true` when they were kept.
    ///
    /// Nothing is answered here: the constructor's own route counts it or not
    /// ([`StdHost::template_block_built`]). The
    /// registration reads what the settings do not know, and counts it.
    pub fn retain_wall(&mut self, ctor: &MethodRef, block: &Value, args: &[Value]) -> bool {
        let Value::Host(handle) = block else {
            return false;
        };
        let Some(marker) = java_block(handle) else {
            return false;
        };
        if ctor.owner != CLASS
            || ctor.descriptor != PROPS_CTOR
            || !declaration_constructor(ctor, args)
            || jar_object::key_class(marker) != Some(CLASS)
            || !self
                .runtime
                .host
                .wall_class_exact(&|mixin| self.wall_shape_cache(CLASS, mixin))
        {
            return false;
        }
        let host = &mut self.runtime.host;
        if !host.wall_states_exact(marker) {
            return false;
        }
        let Some(mut settings) = args
            .first()
            .and_then(expect_ref)
            .and_then(|builder| host.block_property_builders.get(builder))
            .filter(|row| row.id().is_some())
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
        if !row.insert(TEMPLATE.into(), STONE_BRICK_WALL.to_owned()) {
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
    const PLAIN: &str = "net/minecraft/world/level/block/WallBlock#07";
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

    fn session(host: StdHost) -> HostSession {
        HostSession::new(
            NativeJar::default(),
            host,
            std::sync::Arc::new(Routes::default()),
        )
    }

    /// `ofLegacyCopy(source)` or `of()`, then `setId(demo:wall)` and `chain`.
    fn builder(host: &mut StdHost, source: Option<&str>, chain: Chain<'_>) -> Value {
        let setter = |name: &str, params: &str| {
            member(
                BLOCK_PROPERTIES_CLASS,
                name,
                &format!("({params}){BLOCK_PROPERTIES_DESC}"),
            )
        };
        let source =
            source.map(|id| crate::runtime::game_object::server_value(format!("game/block/minecraft:{id}")));
        let (factory, params) = match source {
            Some(_) => (
                "ofLegacyCopy",
                "Lnet/minecraft/world/level/block/state/BlockBehaviour;",
            ),
            None => ("of", ""),
        };
        let args: Vec<_> = source.into_iter().collect();
        let builder = host.invoke(&setter(factory, params), &args).unwrap();
        let id = host_ids::resource_key_named(BLOCK, "demo:wall");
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

    /// What the bridge does after `new WallBlock(builder)` ran: record the states, then keep the
    /// settings. Whether they were kept.
    fn construct(ctx: &mut HostContext<'_, '_>, hooks: BlockHooks, builder: &Value) -> bool {
        let ctor = member(CLASS, "<init>", PROPS_CTOR);
        let block = object(PLAIN);
        let args = std::slice::from_ref(builder);
        let Some(plan) = ctx.block_declaration(hooks, &ctor, &block, args) else {
            return false;
        };
        let values: Vec<_> = plan
            .fields()
            .iter()
            .map(|source| match source {
                PropertySource::Captured(value) => value.clone(),
                _ => panic!("a wall's properties are captured"),
            })
            .collect();
        assert!(plan.finish(ctx.runtime.host, &values));
        ctx.retain_wall(&ctor, &block, args)
    }

    /// Register `marker` as `demo:wall` by `Registry.{name}`: its row's declaration.
    fn register(host: &mut StdHost, name: &str, marker: &str) -> Option<RegistryDeclaration> {
        let result = match name {
            "registerForHolder" => "Lnet/minecraft/core/Holder$Reference;",
            _ => "Ljava/lang/Object;",
        };
        host.invoke(
            &member(
                "net/minecraft/core/Registry",
                name,
                &format!("(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/ResourceKey;Ljava/lang/Object;){result}"),
            ),
            &[
                host_registry::registry(BLOCK),
                host_ids::resource_key_named(BLOCK, "demo:wall"),
                object(marker),
            ],
        )
        .unwrap();
        let row = host.registrations.last().unwrap();
        assert_eq!(
            (row.registry.as_str(), row.id.as_str()),
            (BLOCK, "demo:wall")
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

    /// [`omitted`], and the tag every declared wall counts.
    fn declared(settings: &[&str]) -> BTreeMap<String, usize> {
        let mut keys = omitted(settings);
        keys.insert(TAG.to_owned(), 1);
        keys
    }

    #[test]
    fn the_template_is_a_wall_block_with_the_pinned_states() {
        assert_eq!(
            crate::runtime::vanilla_blocks::block_class(STONE_BRICK_WALL),
            Some(CLASS)
        );
        let base = bases::base(CLASS).unwrap();
        assert_eq!(TEMPLATE_STATES.map(|(_, field, ..)| field), base.properties);
        assert_eq!(
            TEMPLATE_STATES.map(|(_, field, _, value)| (field, value)),
            base.default
        );
    }

    /// 26.3 has 324 states of a wall: past the eager bound, so no graph is made of them.
    #[test]
    fn a_wall_starts_at_its_pinned_default_state() {
        let mut session = session(StdHost::new());
        let mut ctx = session.enter();
        let builder = builder(ctx.runtime.host, Some("stone"), &[]);
        assert!(construct(&mut ctx, BlockHooks::default(), &builder));
        let host = &mut *ctx.runtime.host;
        let block = Value::Host(host.jvm_block_owners[PLAIN].block.clone());
        let get = member(CLASS, "defaultBlockState", &format!("(){STATE_DESC}"));
        let Some(Value::Host(state)) = host.jvm_block_call(&get, &block, &[]).unwrap() else {
            panic!("no default state")
        };
        let row = &host.block_states[state.key()].1;
        assert_eq!(row.len(), TEMPLATE_STATES.len());
        for (name, _, _, value) in TEMPLATE_STATES {
            assert_eq!(row[name], value, "{name}");
        }
        assert_eq!(host.jvm_state_count(&state), Some(324));
        assert!(host.jvm_lazy_block(&state).is_some());
    }

    /// Stoneworks: `new WallBlock(ofLegacyCopy(base).forceSolidOn())` with its id set, then
    /// `registerForHolder`. Every setting the template would lend is written, and none of its
    /// properties is.
    #[test]
    fn a_wall_with_known_settings_declares_the_wall_template() {
        for (source, hardness, resistance, color, sounds) in [
            ("stone", "1.5", "6", "11", "minecraft:stone"),
            ("sandstone", "0.8", "0.8", "2", "minecraft:stone"),
            ("deepslate", "3", "6", "59", "minecraft:deepslate"),
        ] {
            for road in ["registerForHolder", "register"] {
                let mut session = session(StdHost::new());
                let mut ctx = session.enter();
                let solid: Chain<'_> = &[("forceSolidOn", "", vec![])];
                let builder = builder(ctx.runtime.host, Some(source), solid);
                assert!(construct(&mut ctx, BlockHooks::default(), &builder));
                let host = &mut *ctx.runtime.host;
                assert_eq!(host.unknown_host_call_count(), 0);
                let Some(RegistryDeclaration::Block {
                    template,
                    properties,
                    ..
                }) = register(host, road, PLAIN)
                else {
                    panic!("{source}: no declaration")
                };
                assert_eq!(template, STONE_BRICK_WALL);
                assert_eq!(
                    properties,
                    beside_defaults([
                        ("default_state:east", "none"),
                        ("default_state:north", "none"),
                        ("default_state:south", "none"),
                        ("default_state:up", "true"),
                        ("default_state:waterlogged", "false"),
                        ("default_state:west", "none"),
                        ("explosion_resistance", resistance),
                        ("friction", "0.6"),
                        ("hardness", hardness),
                        ("instrument", "BASEDRUM"),
                        ("map_color", color),
                        ("occludes", "true"),
                        ("requires_tool", "true"),
                        ("sounds", sounds),
                    ]),
                    "{source}"
                );
                // The color and the instrument it would lend are stated, the solid flag is not.
                assert_eq!(counts(host), declared(&["forceSolidOn"]), "{source} {road}");
            }
        }
    }

    /// `of()` is no stone: the template's own hardness and tool rule never show.
    #[test]
    fn an_empty_builder_declares_the_builders_defaults() {
        let mut session = session(StdHost::new());
        let mut ctx = session.enter();
        let builder = builder(ctx.runtime.host, None, &[]);
        assert!(construct(&mut ctx, BlockHooks::default(), &builder));
        // Once only.
        let ctor = member(CLASS, "<init>", PROPS_CTOR);
        assert!(!ctx.retain_wall(&ctor, &object(PLAIN), std::slice::from_ref(&builder)));
        let host = &mut *ctx.runtime.host;
        let Some(RegistryDeclaration::Block { properties, .. }) =
            register(host, "registerForHolder", PLAIN)
        else {
            panic!("no declaration")
        };
        assert_eq!(
            properties,
            beside_defaults([
                ("default_state:east", "none"),
                ("default_state:north", "none"),
                ("default_state:south", "none"),
                ("default_state:up", "true"),
                ("default_state:waterlogged", "false"),
                ("default_state:west", "none"),
                ("explosion_resistance", "0"),
                ("friction", "0.6"),
                ("hardness", "0"),
                ("occludes", "true"),
                ("requires_tool", "false"),
            ])
        );
        assert_eq!(counts(host), declared(&["forceSolidOn"]));
    }

    #[test]
    fn unknown_or_uncarried_settings_are_counted_and_declare_nothing() {
        let chains: [(Chain<'_>, &str); 4] = [
            (&[("noCollision", "", vec![])], BEHAVIOUR),
            (&[("randomTicks", "", vec![])], BEHAVIOUR),
            (&[("speedFactor", "F", vec![Value::Float(0.4)])], BEHAVIOUR),
            (&[("jumpFactor", "F", vec![Value::Float(0.5)])], BEHAVIOUR),
        ];
        for (chain, reason) in chains {
            let mut session = session(StdHost::new());
            let mut ctx = session.enter();
            let builder = builder(ctx.runtime.host, None, chain);
            assert!(construct(&mut ctx, BlockHooks::default(), &builder));
            let host = &mut *ctx.runtime.host;
            assert_eq!(register(host, "registerForHolder", PLAIN), None);
            assert_eq!(counts(host), once(&[reason]), "{chain:?}");
        }
        for (unknown, reason) in [
            (facet::DESTROY_TIME, UNKNOWN),
            (facet::FULL_COPY, UNKNOWN),
            (facet::COLLISION, BEHAVIOUR),
        ] {
            let mut session = session(StdHost::new());
            let mut ctx = session.enter();
            let builder = builder(ctx.runtime.host, None, &[]);
            builder_row_mut(
                &mut ctx.runtime.host.block_property_builders,
                expect_ref(&builder).unwrap(),
            )
            .unwrap()
            .mark_unknown(unknown);
            assert!(construct(&mut ctx, BlockHooks::default(), &builder));
            let host = &mut *ctx.runtime.host;
            assert_eq!(register(host, "registerForHolder", PLAIN), None);
            assert_eq!(counts(host), once(&[reason]), "{unknown}");
        }
    }

    /// Never a cube: a wall whose states, default or class are not proven has no declaration.
    #[test]
    fn an_unproven_wall_is_counted_and_declares_nothing() {
        let hooked = BlockHooks {
            register: true,
            ..Default::default()
        };
        let graph = BlockHooks {
            graph: true,
            ..Default::default()
        };
        for hooks in [hooked, graph] {
            let mut session = session(StdHost::new());
            let mut ctx = session.enter();
            let builder = builder(ctx.runtime.host, Some("stone"), &[]);
            assert!(!construct(&mut ctx, hooks.clone(), &builder));
            let host = &mut *ctx.runtime.host;
            assert_eq!(register(host, "registerForHolder", PLAIN), None);
            assert_eq!(counts(host), once(&[UNPROVEN]), "{hooks:?}");
        }
        // What changes after the constructor ran is read at the registration.
        let edits: [&dyn Fn(&mut StdHost); 4] = [
            &|host| {
                let own = Value::Host(host.jvm_block_owners[PLAIN].block.clone());
                host.forget_default(&own);
            },
            &|host| {
                host.block_default_states
                    .get_mut(PLAIN)
                    .unwrap()
                    .insert("up".into(), "false".into());
            },
            &|host| {
                host.block_state_properties
                    .get_mut(PLAIN)
                    .unwrap()
                    .remove("waterlogged");
            },
            &|host| {
                host.unknown_block_state_definitions.insert(PLAIN.into());
            },
        ];
        for (index, edit) in edits.iter().enumerate() {
            let mut session = session(StdHost::new());
            let mut ctx = session.enter();
            let builder = builder(ctx.runtime.host, Some("stone"), &[]);
            assert!(construct(&mut ctx, BlockHooks::default(), &builder));
            let host = &mut *ctx.runtime.host;
            edit(host);
            assert_eq!(register(host, "registerForHolder", PLAIN), None, "{index}");
            assert_eq!(counts(host), once(&[UNPROVEN]), "{index}");
        }
    }

    #[test]
    fn a_subclass_or_an_unsettled_selection_keeps_nothing() {
        let ctor = member(CLASS, "<init>", PROPS_CTOR);
        for marker in ["demo/OwnWall#07", PLAIN] {
            let mut session = session(StdHost::new());
            let mut ctx = session.enter();
            let builder = builder(ctx.runtime.host, Some("stone"), &[]);
            assert!(construct(&mut ctx, BlockHooks::default(), &builder));
            let host = &mut *ctx.runtime.host;
            // The same proven states under the other name.
            host.block_property_builders.remove(PLAIN);
            if marker != PLAIN {
                let states = host.block_state_properties[PLAIN].clone();
                let default = host.block_default_states[PLAIN].clone();
                let mut owner = host.jvm_block_owners[PLAIN].clone();
                owner.block = HostRef::new(HostKind::JarObject, marker);
                host.block_state_properties.insert(marker.into(), states);
                host.block_default_states.insert(marker.into(), default);
                host.jvm_block_owners.insert(marker.into(), owner);
            } else {
                host.install_game_mixins(GameMixins::Pending);
            }
            assert!(!ctx.retain_wall(&ctor, &object(marker), std::slice::from_ref(&builder)));
            let host = &*ctx.runtime.host;
            assert_eq!(host.inferred_declaration(BLOCK, &object(marker)), None);
        }
    }

    /// The block names its item and the item its block: both links or neither.
    #[test]
    fn a_declared_wall_and_its_item_name_each_other() {
        for (chain, declared) in [(&[][..], true), (&[("noCollision", "", vec![])][..], false)] {
            let mut session = session(StdHost::new());
            let mut ctx = session.enter();
            let builder = builder(ctx.runtime.host, Some("stone"), chain);
            assert!(construct(&mut ctx, BlockHooks::default(), &builder));
            let host = &mut *ctx.runtime.host;
            assert_eq!(
                register(host, "registerForHolder", PLAIN).is_some(),
                declared
            );
            let item = "net/minecraft/world/item/BlockItem#09";
            host.note_block_item(item, &object(PLAIN));
            host.inferred_declarations
                .insert("minecraft:item/demo:wall".into());
            host.registrations.push(RegistryEntry {
                registry: "minecraft:item".into(),
                id: "demo:wall".into(),
                value: object(item),
                declaration: Some(RegistryDeclaration::Item {
                    template: INFERRED_ITEM_TEMPLATE.to_owned(),
                    properties: BTreeMap::new(),
                }),
            });
            NativeJar::default().link_block_items(host);
            assert_eq!(counts(host).contains_key(UNDECLARED_BLOCK), !declared);
            assert_eq!(counts(host).contains_key(TAG), declared);
            let Some(RegistryDeclaration::Item { properties, .. }) =
                &host.registrations[1].declaration
            else {
                panic!("item declaration")
            };
            assert_eq!(
                properties.get(BLOCK_PROPERTY).map(String::as_str),
                declared.then_some("demo:wall")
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
                assert_eq!(block.template, STONE_BRICK_WALL);
                assert_eq!(block.block_item.as_deref(), Some("demo:wall"));
                assert!(!block.item);
                assert!(block.state_properties.is_empty());
            }
        }
    }
}

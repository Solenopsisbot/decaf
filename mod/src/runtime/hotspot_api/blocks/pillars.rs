//! What a block built by 26.3 `new RotatedPillarBlock(Properties)` itself declares.
//!
//! The constructor (javap) is `super(properties)` (0..2), then registers `axis=y` (5..22), so
//! such a block has its builder's settings, the one property `axis` and that default ([`bases`]).
//! `getStateForPlacement` (0..20) is the default state with `axis` set to the clicked face's:
//! with no other property, a placed state never depends on the default. `rotate` reads and
//! writes `axis` alone, and the class overrides nothing else.
//!
//! The declaration names a vanilla block of the same class, [`TEMPLATE`]. The stone template of a
//! plain block would keep the states and lose the placement and the rotation. The template owns
//! `axis`: Sunrise refuses a second declaration of it (`doors.rs`).
//!
//! The constructor stays counted by its ordinary route: nothing here answers it. Once its state
//! definition is proved, [`HostContext::retain_pillar`] keeps the builder's settings on the block,
//! which is what lets its registration, by `register` or `registerForHolder`, declare it. A block
//! with a setting the declaration carries unknown is kept too, so that its registration counts
//! that and declares nothing. One with its own collision, speed, jump or random ticks is not
//! kept, and neither is a subclass, whose methods are its own.
//!
//! A selected handler on `registerDefaultState` leaves the default unknown. It is then left out,
//! as for every other block, and `block_hooks` has counted both of the constructor's writes.
use super::*;
use crate::runtime::holder_blocks::plain_behaviour;

pub(crate) const CLASS: &str = bases::ROTATED_PILLAR;
const TEMPLATE_KEY: &str = "__template";
/// `RotatedPillarBlock` too. Beyond the settings the declaration writes out, its builder has a
/// map color and `BASEDRUM` only (`Blocks.<clinit>` 20222..20259): the sound is the builder's
/// default, as it is for a pillar that sets none.
const TEMPLATE: &str = "minecraft:purpur_pillar";
/// What the template lends whatever the block's own builder set.
const LENDS: [&str; 2] = ["mapColor", "instrument"];
const AXIS: &str = "axis";

/// The settings no declaration can be made without knowing (`undeclarable_builder_record`).
const CARRIED: u32 = facet::DESTROY_TIME
    | facet::EXPLOSION_RESISTANCE
    | facet::FRICTION
    | facet::REQUIRES_TOOL
    | facet::OCCLUSION;

/// Whether `property` is already on the template `builder`'s block was given.
pub(crate) fn on_template(builder: &BuilderSettings, property: &str) -> bool {
    property == AXIS
        && builder
            .get(TEMPLATE_KEY)
            .is_some_and(|given| given.as_str() == TEMPLATE)
}

impl StdHost {
    /// Whether `block` is an object of exactly `RotatedPillarBlock` that
    /// [`HostContext::retain_pillar`] kept, with its states still the proven ones.
    pub(crate) fn is_retained_pillar(&self, block: &Value) -> bool {
        // An object, never text that spells its key.
        jar_object::object_class(block) == Some(CLASS)
            && expect_ref(block).is_some_and(|marker| {
                self.pillar_states_proven(marker)
                    && self
                        .block_property_builders
                        .get(marker)
                        .is_some_and(|row| on_template(row, AXIS))
            })
    }

    fn pillar_states_proven(&self, marker: &str) -> bool {
        self.jvm_block_owners
            .get(marker)
            .is_some_and(|owner| owner.vanilla_base == CLASS)
            && !self.unknown_block_state_definitions.contains(marker)
            && self
                .block_state_properties
                .get(marker)
                .is_some_and(|states| {
                    states.len() == 1
                        && states.get(AXIS).is_some_and(|info| {
                            info.field == "AXIS" && info.values == ["x", "y", "z"]
                        })
                })
    }

    /// Whether a pillar keeps the builder it was handed and places as the game's does: no jar
    /// replaces the class, no selected Mixin runs in its constructor or changes the builder, and
    /// none on the class does more than read or add members.
    fn pillar_class_exact(&self) -> bool {
        !self.is_neoforge_game_classes()
            && self.block_subclass_keeps_builder(CLASS, PROPS_CTOR)
            && self.game_class_exact(CLASS)
    }
}

impl HostContext<'_, '_> {
    /// Keep the settings of a direct `new RotatedPillarBlock(properties)` on the block, once
    /// [`BlockDeclaration::finish`] has recorded its states. `true` when they were kept.
    ///
    /// Nothing is answered or uncounted: the constructor has been counted by its own route.
    pub fn retain_pillar(&mut self, ctor: &MethodRef, block: &Value, args: &[Value]) -> bool {
        let Value::Host(handle) = block else {
            return false;
        };
        let Some(marker) = java_block(handle) else {
            return false;
        };
        if jar_object::key_class(marker) != Some(CLASS)
            || ctor.owner != CLASS
            || ctor.descriptor != PROPS_CTOR
            || !declaration_constructor(ctor, args)
        {
            return false;
        }
        let host = &mut self.runtime.host;
        if !host.pillar_class_exact() || !host.pillar_states_proven(marker) {
            return false;
        }
        let Some(mut settings) = args
            .first()
            .and_then(expect_ref)
            .and_then(|builder| host.block_property_builders.get(builder))
            .filter(|row| row.id().is_some() && (row.unknown(CARRIED) || plain_behaviour(row)))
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
        if !row.insert(TEMPLATE_KEY.into(), TEMPLATE.to_owned()) {
            return false;
        }
        for setting in LENDS {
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
    use crate::runtime::{GameMixins, host_ids, host_registry};

    const BLOCK: &str = "minecraft:block";
    const PILLAR: &str = "net/minecraft/world/level/block/RotatedPillarBlock#07";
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

    fn setter(name: &str, params: &str) -> MethodRef {
        member(
            BLOCK_PROPERTIES_CLASS,
            name,
            &format!("({params}){BLOCK_PROPERTIES_DESC}"),
        )
    }

    /// `ofFullCopy(source)`, or `of()`, then `setId(demo:pillar)` and `chain`.
    fn builder(host: &mut StdHost, source: Option<&str>, chain: Chain<'_>) -> Value {
        let builder = match source {
            Some(id) => Host::invoke(
                host,
                &setter(
                    "ofFullCopy",
                    "Lnet/minecraft/world/level/block/state/BlockBehaviour;",
                ),
                &[crate::runtime::game_object::server_value(format!(
                    "game/block/minecraft:{id}"
                ))],
            ),
            None => Host::invoke(host, &setter("of", ""), &[]),
        }
        .unwrap();
        let key = host_ids::resource_key_named(BLOCK, "demo:pillar");
        Host::invoke_instance(
            host,
            &setter("setId", "Lnet/minecraft/resources/ResourceKey;"),
            &builder,
            &[key],
        )
        .unwrap();
        for (name, params, args) in chain {
            Host::invoke_instance(host, &setter(name, params), &builder, args).unwrap();
        }
        builder
    }

    /// What the bridge does after the counted constructor: commit the states, then the settings.
    fn construct(ctx: &mut HostContext<'_, '_>, hooks: BlockHooks, builder: &Value) -> bool {
        let ctor = member(CLASS, "<init>", PROPS_CTOR);
        let args = std::slice::from_ref(builder);
        let Some(plan) = ctx.block_declaration(hooks, &ctor, &object(PILLAR), args) else {
            return false;
        };
        let values: Vec<_> = plan
            .fields()
            .iter()
            .map(|source| match source {
                PropertySource::Captured(value) => value.clone(),
                _ => panic!("a pillar's property must be captured"),
            })
            .collect();
        plan.finish(ctx.runtime.host, &values) && ctx.retain_pillar(&ctor, &object(PILLAR), args)
    }

    fn register(host: &mut StdHost, name: &str, result: &str) -> Option<RegistryDeclaration> {
        let method = member(
            "net/minecraft/core/Registry",
            name,
            &format!(
                "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/ResourceKey;Ljava/lang/Object;){result}"
            ),
        );
        let key = host_ids::resource_key_named(BLOCK, "demo:pillar");
        Host::invoke(
            host,
            &method,
            &[host_registry::registry(BLOCK), key, object(PILLAR)],
        )
        .unwrap();
        let row = host.registrations.last().unwrap();
        assert_eq!(
            (row.registry.as_str(), row.id.as_str()),
            (BLOCK, "demo:pillar")
        );
        row.declaration.clone()
    }

    fn for_holder(host: &mut StdHost) -> Option<RegistryDeclaration> {
        register(
            host,
            "registerForHolder",
            "Lnet/minecraft/core/Holder$Reference;",
        )
    }

    fn properties(declaration: Option<RegistryDeclaration>) -> BTreeMap<String, String> {
        match declaration {
            Some(RegistryDeclaration::Block {
                template,
                properties,
                item,
            }) => {
                assert_eq!((template.as_str(), item), (TEMPLATE, true));
                properties
            }
            other => panic!("{other:?}"),
        }
    }

    fn rows(values: &[(&str, &str)]) -> BTreeMap<String, String> {
        values
            .iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect()
    }

    fn counts(host: &StdHost) -> BTreeMap<String, usize> {
        host.unknown_host_calls().into_iter().collect()
    }

    fn omitted(settings: &[&str]) -> BTreeMap<String, usize> {
        settings
            .iter()
            .map(|setting| {
                let bit = uncarried::block_setting(setting);
                assert_ne!(bit, 0, "{setting}");
                let (_, key) = uncarried::BLOCK_KEYS[bit.trailing_zeros() as usize];
                (key.to_owned(), 1)
            })
            .collect()
    }

    /// Stoneworks' 14: `new RotatedPillarBlock(ofFullCopy(base).setId(key))`, each with the
    /// settings of its own vanilla base. Both registration roads declare and count the same.
    #[test]
    fn stoneworks_pillars_declare_a_pillar_with_their_bases_settings() {
        assert_eq!(crate::runtime::vanilla_blocks::block_class(TEMPLATE), Some(CLASS));
        for (source, hardness, resistance, sounds) in [
            ("stone", "1.5", "6", false),
            ("andesite", "1.5", "6", false),
            ("granite", "1.5", "6", false),
            ("diorite", "1.5", "6", false),
            ("deepslate", "3", "6", true),
            ("calcite", "0.75", "0.75", true),
            ("tuff", "1.5", "6", true),
            ("blackstone", "1.5", "6", false),
            ("nether_bricks", "2", "6", true),
            ("end_stone", "3", "9", false),
            ("prismarine", "1.5", "6", false),
            ("dark_prismarine", "1.5", "6", false),
            ("sandstone", "0.8", "0.8", false),
            ("red_sandstone", "0.8", "0.8", false),
        ] {
            let mut lost = vec!["mapColor", "instrument"];
            if sounds {
                lost.push("sound");
            }
            for holder in [true, false] {
                let mut session = session();
                let mut ctx = session.enter();
                let builder = builder(ctx.runtime.host, Some(source), &[]);
                assert!(
                    construct(&mut ctx, BlockHooks::default(), &builder),
                    "{source}"
                );
                assert_eq!(ctx.host().unknown_host_call_count(), 0);
                let host = &mut *ctx.runtime.host;
                let declared = if holder {
                    for_holder(host)
                } else {
                    register(host, "register", "Ljava/lang/Object;")
                };
                assert_eq!(
                    properties(declared),
                    rows(&[
                        ("default_state:axis", "y"),
                        ("explosion_resistance", resistance),
                        ("friction", "0.6"),
                        ("hardness", hardness),
                        ("occludes", "true"),
                        ("requires_tool", "true"),
                    ]),
                    "{source}"
                );
                assert_eq!(counts(host), omitted(&lost), "{source}");
            }
        }
    }

    /// The template lends its own value for a setting left out, and its color and instrument.
    #[test]
    fn an_empty_builder_declares_the_builders_defaults() {
        let mut session = session();
        let mut ctx = session.enter();
        let builder = builder(ctx.runtime.host, None, &[]);
        assert!(construct(&mut ctx, BlockHooks::default(), &builder));
        assert_eq!(
            properties(for_holder(ctx.runtime.host)),
            rows(&[
                ("default_state:axis", "y"),
                ("explosion_resistance", "0"),
                ("friction", "0.6"),
                ("hardness", "0"),
                ("occludes", "true"),
                ("requires_tool", "false"),
            ])
        );
        assert_eq!(counts(ctx.host()), omitted(&["mapColor", "instrument"]));
    }

    /// Kiwi's and SnowRealMagic's handlers on `registerDefaultState`: the default is unknown, and
    /// is never declared as the constructor's.
    #[test]
    fn a_hooked_default_is_left_out() {
        let mut session = session();
        let mut ctx = session.enter();
        let builder = builder(ctx.runtime.host, Some("stone"), &[]);
        let hooks = BlockHooks {
            register: true,
            ..Default::default()
        };
        // `block_hooks` counts both of the constructor's writes.
        assert_eq!(
            hooks.intercepted_calls(&member(CLASS, "<init>", PROPS_CTOR)),
            2
        );
        assert!(construct(&mut ctx, hooks, &builder));
        let properties = properties(for_holder(ctx.runtime.host));
        assert_eq!(properties["hardness"], "1.5");
        assert!(!properties.keys().any(|key| key.contains("axis")));
    }

    #[test]
    fn unknown_settings_are_counted_and_declare_nothing() {
        let unknown_setter: Chain<'_> = &[("setFlammable", "", vec![])];
        for (source, chain) in [(Some("cobblestone"), &[][..]), (None, unknown_setter)] {
            let mut session = session();
            let mut ctx = session.enter();
            let builder = builder(ctx.runtime.host, source, chain);
            assert!(construct(&mut ctx, BlockHooks::default(), &builder));
            assert!(!counts(ctx.host()).contains_key(UNKNOWN));
            assert_eq!(for_holder(ctx.runtime.host), None, "{source:?}");
            assert_eq!(counts(ctx.host())[UNKNOWN], 1, "{source:?}");
        }
    }

    #[test]
    fn uncarried_behaviour_or_an_unproven_graph_declares_nothing() {
        let chains: [Chain<'_>; 4] = [
            &[("noCollision", "", vec![])],
            &[("randomTicks", "", vec![])],
            &[("speedFactor", "F", vec![Value::Float(0.4)])],
            &[("jumpFactor", "F", vec![Value::Float(0.5)])],
        ];
        for chain in chains {
            let mut session = session();
            let mut ctx = session.enter();
            let builder = builder(ctx.runtime.host, Some("stone"), chain);
            assert!(
                !construct(&mut ctx, BlockHooks::default(), &builder),
                "{chain:?}"
            );
            assert_eq!(for_holder(ctx.runtime.host), None, "{chain:?}");
        }
        let mut session = session();
        let mut ctx = session.enter();
        let builder = builder(ctx.runtime.host, Some("stone"), &[]);
        let hooks = BlockHooks {
            graph: true,
            ..Default::default()
        };
        assert!(!construct(&mut ctx, hooks, &builder));
        assert_eq!(for_holder(ctx.runtime.host), None);
    }

    #[test]
    fn an_unproved_pillar_keeps_nothing() {
        let kept = |change: &dyn Fn(&mut StdHost), block: &str| {
            let mut session = session();
            let mut ctx = session.enter();
            let builder = builder(ctx.runtime.host, Some("stone"), &[]);
            assert!(construct(&mut ctx, BlockHooks::default(), &builder));
            ctx.runtime.host.block_property_builders.remove(PILLAR);
            change(ctx.runtime.host);
            let ctor = member(CLASS, "<init>", PROPS_CTOR);
            let kept = ctx.retain_pillar(&ctor, &object(block), std::slice::from_ref(&builder));
            assert_eq!(for_holder(ctx.runtime.host).is_some(), kept, "{block}");
            kept
        };
        assert!(kept(&|_| {}, PILLAR));
        // A mod's subclass, another pillar class, a block with no states, no JVM object.
        for block in [
            "demo/Log#07",
            "net/minecraft/world/level/block/HayBlock#07",
            "net/minecraft/world/level/block/RotatedPillarBlock#08",
            "net/minecraft/world/level/block/RotatedPillarBlock#7",
        ] {
            assert!(!kept(&|_| {}, block), "{block}");
        }
        let changes: [&dyn Fn(&mut StdHost); 4] = [
            &|host| host.install_game_mixins(GameMixins::Pending),
            &|host| {
                host.block_state_properties.remove(PILLAR);
            },
            &|host| {
                host.unknown_block_state_definitions.insert(PILLAR.into());
            },
            &|host| {
                let states = host.block_state_properties.get_mut(PILLAR).unwrap();
                let axis = states["axis"].clone();
                states.insert("other".into(), axis);
            },
        ];
        for (index, change) in changes.iter().enumerate() {
            assert!(!kept(*change, PILLAR), "{index}");
        }
    }

    /// A definition that changed after the block was kept, and a text spelling its key.
    #[test]
    fn only_the_kept_object_with_its_proven_states_is_a_pillar() {
        let mut session = session();
        let mut ctx = session.enter();
        let builder = builder(ctx.runtime.host, Some("stone"), &[]);
        assert!(construct(&mut ctx, BlockHooks::default(), &builder));
        let host = &mut *ctx.runtime.host;
        assert!(host.is_retained_pillar(&object(PILLAR)));
        let text = Value::Ref(Some(PILLAR.into()));
        assert!(!host.is_retained_pillar(&text));
        assert_eq!(host.declare_holder_block("demo:pillar", &text), None);
        host.unknown_block_state_definitions.insert(PILLAR.into());
        assert!(!host.is_retained_pillar(&object(PILLAR)));
        assert_eq!(for_holder(host), None);
    }
}

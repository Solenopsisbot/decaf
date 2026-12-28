//! What a block built by 26.3 `DoorBlock(BlockSetType, Properties)` declares.
//!
//! The constructor (javap) is `super(properties.sound(type.soundType()))` (0..9), so it writes the
//! set type's sound to the builder itself, then stores `type` (12..14) and registers the default
//! [`bases`] pins (17..90). Everything else a door block holds is its builder's.
//!
//! The constructor is counted by its ordinary route unless the block's record is the whole of what
//! it did ([`StdHost::template_block_built`]). Once its state definition is proved,
//! [`HostContext::retain_door`] keeps the builder's settings on the block,
//! which is what lets its registration declare it.
//!
//! Only an exact DoorBlock takes its set type's vanilla template. The template supplies
//! the five door properties, both halves and their interaction. Sunrise refuses duplicate
//! state declarations. Subclasses remain undeclared because their placement and use
//! cannot be inferred from the parent or represented by an inert block.
//!
//! A set type the game does not hold in a `BlockSetType` constant, or one no plain vanilla door
//! uses (`COPPER`'s weathers and waxes by its id), declares nothing.
use super::*;

pub(crate) const CLASS: &str = bases::DOOR;
pub(crate) const CTOR: &str = bases::DOOR_CTOR;
const SET_TYPE: &str = "net/minecraft/world/level/block/state/properties/BlockSetType";
const TEMPLATE: &str = "__template";

/// The door of `BlockSetType.IRON`, the one set type here no hand opens. `DoorBlock.isWoodenDoor`
/// asks the set type's `canOpenByHand`. The engine answers it for every id that ends in `_door`
/// but `minecraft:iron_door`: villagers and zombies open a mod's iron door. Its constructor stays
/// counted.
pub(super) const SHUT: &str = "minecraft:iron_door";

const BURNS: &[&str] = &["instrument", "ignitedByLava"];
/// Each `BlockSetType` constant a vanilla `DoorBlock` of 26.3 is built with, that door, and what
/// its builder has beyond every door's map color and `PushReaction.POPPED` (`Blocks.<clinit>`).
const TEMPLATES: [(&str, &str, &[&str]); 14] = [
    ("OAK", "minecraft:oak_door", BURNS),
    ("SPRUCE", "minecraft:spruce_door", BURNS),
    ("BIRCH", "minecraft:birch_door", BURNS),
    ("JUNGLE", "minecraft:jungle_door", BURNS),
    ("ACACIA", "minecraft:acacia_door", BURNS),
    ("CHERRY", "minecraft:cherry_door", BURNS),
    ("DARK_OAK", "minecraft:dark_oak_door", BURNS),
    ("PALE_OAK", "minecraft:pale_oak_door", BURNS),
    ("MANGROVE", "minecraft:mangrove_door", BURNS),
    ("POPLAR", "minecraft:poplar_door", BURNS),
    ("BAMBOO", "minecraft:bamboo_door", BURNS),
    ("CRIMSON", "minecraft:crimson_door", &["instrument"]),
    ("WARPED", "minecraft:warped_door", &["instrument"]),
    ("IRON", SHUT, &[]),
];

/// The properties every door template has: name, `BlockStateProperties` field, values.
const TEMPLATE_STATES: [(&str, &str, &[&str]); 5] = [
    (
        "facing",
        "HORIZONTAL_FACING",
        &["north", "south", "west", "east"],
    ),
    ("half", "DOUBLE_BLOCK_HALF", &["upper", "lower"]),
    ("hinge", "DOOR_HINGE", &["left", "right"]),
    ("open", "OPEN", &["true", "false"]),
    ("powered", "POWERED", &["true", "false"]),
];

/// What `new BlockBehaviour$Properties()` holds (26.3 javap): the setting that changes it, and
/// the declaration's property and value.
const DEFAULTS: [(&str, &str, &str); 5] = [
    ("destroyTime", "hardness", "0"),
    ("explosionResistance", "explosion_resistance", "0"),
    ("friction", "friction", "0.6"),
    ("requiresCorrectToolForDrops", "requires_tool", "false"),
    ("noOcclusion", "occludes", "true"),
];

/// `isValidSpawn` as `new BlockBehaviour$Properties()` has it: a sturdy top and a light below 14.
/// The engine keeps the template's answer, taken at the template's light, unless told.
pub(crate) const SPAWN_RULE: (&str, &str) = ("spawn_rule", "default");

/// Whether `property` is already on the template `builder`'s block was given.
pub(crate) fn on_template(builder: &BuilderSettings, property: &str) -> bool {
    builder
        .get(TEMPLATE)
        .is_some_and(|given| TEMPLATES.iter().any(|(_, id, _)| id == given))
        && TEMPLATE_STATES.iter().any(|(name, ..)| *name == property)
}

/// Whether a door of the builder `row` has the methods of a vanilla one. `unmixed`: no Mixin is on
/// the class. `read`: none but [`CULLING`].
///
/// That Mixin has one method of its own interface, which answers "draw it". More Culling asks it
/// of the block a face touches, before it asks whether that block occludes: the face of a
/// neighbour that touches a door is drawn. The face against a `noOcclusion` door is drawn without
/// it too, as such a block hides none. Any other door's would be hidden.
fn methods_kept(unmixed: bool, read: bool, row: &BuilderSettings) -> bool {
    unmixed || read && row.contains_key("noOcclusion") && !row.unknown(facet::OCCLUSION)
}

/// More Culling 1.9.2's Mixin on `DoorBlock`, by name and content ([`HostContext::read_on`]).
pub(super) const CULLING: (&str, &str) = (
    "ca/fxco/moreculling/mixin/blocks/DoorBlock_cullAgainstMixin",
    "c25eeaa20ea68dff054e71482c2ff26783da29e5635a6a07af81266086ecf07a",
);

impl StdHost {
    /// Whether a door keeps the builder it was handed and its set type is vanilla's: no selected
    /// Mixin may run in the constructor or the `sound` it calls, change the builder or change a
    /// set type.
    pub(crate) fn door_constructor_exact(&self) -> bool {
        self.block_subclass_keeps_builder(CLASS, CTOR, &|_| false)
            && self.game_class_exact(SET_TYPE)
            && self.game_builder_exact(&MethodRef {
                owner: BLOCK_PROPERTIES_CLASS.into(),
                name: "sound".into(),
                descriptor: format!(
                    "(Lnet/minecraft/world/level/block/SoundType;){BLOCK_PROPERTIES_DESC}"
                ),
            })
    }
}

/// Spell out, on the declaration of any block, each setting its builder never wrote: a template
/// lends its own for one left out. `minecraft:stone` is harder than `of()`, needs a pickaxe, and
/// mobs spawn on it at any light a declaration gives the block.
pub(crate) fn declare_builder_defaults(
    builder: &BuilderSettings,
    properties: &mut BTreeMap<String, String>,
) {
    for (setting, property, value) in DEFAULTS {
        if !builder.contains_key(setting) {
            properties.insert(property.to_owned(), value.to_owned());
        }
    }
    if builder.uncarried() & uncarried::block_setting("isValidSpawn") == 0 {
        properties.insert(SPAWN_RULE.0.to_owned(), SPAWN_RULE.1.to_owned());
    }
}

impl HostContext<'_, '_> {
    /// Keep a door's builder settings on the block, once [`BlockDeclaration::finish`] has
    /// recorded its states. `set_type` is the `BlockSetType` constant the JVM proved the first
    /// argument to be. `true` when they were kept.
    ///
    /// Nothing is answered here: the constructor's own route counts it or not
    /// ([`StdHost::template_block_built`]).
    pub fn retain_door(
        &mut self,
        ctor: &MethodRef,
        block: &Value,
        args: &[Value],
        set_type: &str,
    ) -> bool {
        let Value::Host(handle) = block else {
            return false;
        };
        let (Some(marker), Some((class, _))) =
            (java_block(handle), jar_object::parse_key(handle.key()))
        else {
            return false;
        };
        let Some(&(_, template, lends)) = TEMPLATES.iter().find(|(name, ..)| *name == set_type)
        else {
            return false;
        };
        if class != CLASS
            || ctor.owner != CLASS
            || ctor.descriptor != CTOR
            || !declaration_constructor(ctor, args)
            || !self.runtime.host.door_constructor_exact()
        {
            return false;
        }
        let unmixed = self.runtime.host.game_class_exact(CLASS);
        let read = self
            .runtime
            .host
            .game_class_exact_except(CLASS, &|mixin| self.read_on(CLASS, mixin));
        let host = &mut self.runtime.host;
        let Some(states) = host
            .jvm_block_owners
            .get(marker)
            .filter(|owner| owner.vanilla_base == CLASS)
            .and_then(|_| host.block_state_properties.get(marker))
        else {
            return false;
        };
        if !TEMPLATE_STATES.iter().all(|(name, field, values)| {
            states
                .get(*name)
                .is_some_and(|info| info.field == *field && info.values == *values)
        }) {
            return false;
        }
        let Some(builder) = args.get(properties_argument(ctor)).and_then(expect_ref) else {
            return false;
        };
        // No declaration says that a door has no collision.
        let Some(mut settings) = host
            .block_property_builders
            .get(builder)
            .filter(|row| {
                row.id().is_some()
                    && !row.contains_key("noCollision")
                    && !row.unknown(facet::COLLISION)
            })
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
        if !row.insert(TEMPLATE.into(), template.to_owned()) {
            return false;
        }
        // The set type's sound replaced the builder's, and it is the template's.
        row.clear_uncarried(uncarried::OPAQUE_SOUND_TYPE);
        row.gameplay.sound = Some(template);
        // The template lends these whether or not this builder set the same.
        for setting in ["mapColor", "pushReaction"].iter().chain(lends) {
            row.mark_uncarried(uncarried::block_setting(setting));
        }
        // An unmixed class is asked again when the constructor is counted.
        let proven = !unmixed && methods_kept(unmixed, read, row);
        host.block_property_builders
            .insert(marker.to_owned(), settings);
        if let Some(owner) = host.jvm_block_owners.get_mut(marker) {
            owner.class_proven = proven;
        }
        // The constructor wrote that sound to the live builder: a later block or copy has it.
        if let Some(live) = builder_row_mut(&mut host.block_property_builders, builder) {
            live.mark_uncarried(uncarried::OPAQUE_SOUND_TYPE);
            live.gameplay.sound = Some(template);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::GameMixins;
    use crate::runtime::block_gameplay::beside_defaults;

    const BUILDER: &str = "block/properties/3";
    const PLAIN: &str = "net/minecraft/world/level/block/DoorBlock#07";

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

    fn property(field: &str) -> Value {
        Value::Host(HostRef::new(HostKind::BlockStateProperty, field))
    }

    fn session(host: StdHost) -> HostSession {
        HostSession::new(
            NativeJar::default(),
            host,
            std::sync::Arc::new(Routes::default()),
        )
    }

    fn retain(ctx: &mut HostContext<'_, '_>, block: &str, set_type: &str) -> bool {
        ctx.retain_door(
            &member(CLASS, "<init>", CTOR),
            &object(block),
            &[
                object(&format!("{SET_TYPE}#02")),
                Value::Ref(Some(BUILDER.into())),
            ],
            set_type,
        )
    }

    /// Record the states of `marker` and a builder with `settings`, as the bridge has by the time
    /// it retains the door.
    fn prepare(
        host: &mut StdHost,
        marker: &str,
        extra: &[&str],
        settings: &[(&'static str, &str)],
    ) {
        let values: Vec<_> = bases::base(CLASS)
            .unwrap()
            .properties
            .iter()
            .chain(extra)
            .map(|field| property(field))
            .collect();
        let plan = BlockDeclaration {
            owner: HostRef::new(HostKind::JarObject, marker),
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
        };
        assert!(plan.finish(host, &values));
        let mut row = BuilderSettings::default();
        row.set_id(Some(crate::runtime::host_ids::resource_key_named(
            "minecraft:block",
            "demo:plain_door",
        )));
        for (setting, text) in settings {
            assert!(row.insert((*setting).into(), (*text).to_owned()));
        }
        // The builder's own sound is one the constructor replaces.
        row.mark_uncarried(uncarried::OPAQUE_SOUND_TYPE);
        host.block_property_builders
            .insert(BUILDER.into(), row.into());
    }

    fn declaration(host: &StdHost, marker: &str) -> Option<(String, BTreeMap<String, String>)> {
        match host.inferred_declaration("minecraft:block", &object(marker))? {
            RegistryDeclaration::Block {
                template,
                properties,
                ..
            } => Some((template, properties)),
            other => panic!("{other:?}"),
        }
    }

    /// Register `marker` as `demo:door`: every unknown call that counts.
    fn register(host: &mut StdHost, marker: &str) -> BTreeMap<String, usize> {
        let registry = Host::get_static(
            host,
            &member(
                "net/minecraft/core/registries/BuiltInRegistries",
                "BLOCK",
                "Lnet/minecraft/core/DefaultedRegistry;",
            ),
        )
        .unwrap();
        Host::invoke(
            host,
            &member(
                "net/minecraft/core/Registry",
                "register",
                "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/Identifier;Ljava/lang/Object;)Ljava/lang/Object;",
            ),
            &[registry, identifier_value("demo", "plain_door"), object(marker)],
        )
        .unwrap();
        assert!(host.registrations()[0].declaration.is_some());
        host.unknown_host_calls().into_iter().collect()
    }

    fn omitted(settings: &[&str]) -> BTreeMap<String, usize> {
        settings
            .iter()
            .map(|setting| {
                let bit = uncarried::block_setting(setting);
                assert_ne!(bit, 0, "{setting}");
                (
                    uncarried::BLOCK_KEYS[bit.trailing_zeros() as usize]
                        .1
                        .to_owned(),
                    1,
                )
            })
            .collect()
    }

    fn row(host: &StdHost, marker: &str) -> u32 {
        host.block_property_builders[marker].uncarried()
    }

    #[test]
    fn direct_door_requires_an_intact_definition_and_its_own_set_type() {
        let mut session = session(StdHost::new());
        let mut ctx = session.enter();
        let mut row = BuilderSettings::default();
        row.set_id(Some(crate::runtime::host_ids::resource_key_named(
            "minecraft:block",
            "demo:plain_door",
        )));
        ctx.runtime
            .host
            .block_property_builders
            .insert(BUILDER.into(), row.into());
        let door = object(PLAIN);
        let args = [
            object(&format!("{SET_TYPE}#02")),
            Value::Ref(Some(BUILDER.into())),
        ];
        let ctor = member(CLASS, "<init>", CTOR);
        assert!(
            ctx.block_declaration(
                BlockHooks {
                    graph: true,
                    ..Default::default()
                },
                &ctor,
                &door,
                &args
            )
            .is_none()
        );
        let plan = ctx
            .block_declaration(BlockHooks::default(), &ctor, &door, &args)
            .unwrap();
        let values: Vec<_> = plan
            .fields()
            .iter()
            .map(|source| match source {
                PropertySource::Captured(value) => value.clone(),
                _ => panic!("vanilla door properties must be captured"),
            })
            .collect();
        assert_eq!(values.len(), 5);
        assert!(plan.finish(ctx.runtime.host, &values));
        assert!(!retain(&mut ctx, PLAIN, "COPPER"));
        assert!(retain(&mut ctx, PLAIN, "IRON"));
        assert_eq!(
            declaration(ctx.host(), PLAIN).unwrap().0,
            "minecraft:iron_door"
        );
    }

    #[test]
    fn a_plain_door_declares_its_set_types_door() {
        for (set_type, id, _) in TEMPLATES {
            assert_eq!(crate::runtime::vanilla_blocks::block_class(id), Some(CLASS));
            let mut session = session(StdHost::new());
            let mut ctx = session.enter();
            let settings = [
                ("destroyTime", "3"),
                ("explosionResistance", "4"),
                ("noOcclusion", "true"),
            ];
            prepare(ctx.runtime.host, PLAIN, &[], &settings);
            ctx.runtime.host.list_in_tags("demo:plain_door");
            assert!(retain(&mut ctx, PLAIN, set_type));
            // Once only, and nothing of it is counted before the registration.
            assert!(!retain(&mut ctx, PLAIN, set_type));
            assert_eq!(ctx.host().unknown_host_call_count(), 0);

            let (template, properties) = declaration(ctx.host(), PLAIN).unwrap();
            assert_eq!(template, id);
            assert_eq!(
                properties,
                // The template's own color, push reaction, instrument and lava flag never show.
                beside_defaults([
                    ("default_state:facing", "north"),
                    ("default_state:half", "lower"),
                    ("default_state:hinge", "left"),
                    ("default_state:open", "false"),
                    ("default_state:powered", "false"),
                    ("explosion_resistance", "4"),
                    ("friction", "0.6"),
                    ("hardness", "3"),
                    ("occludes", "false"),
                    ("requires_tool", "false"),
                    // `DoorBlock.<init>` gives the builder its set type's.
                    ("sounds", id),
                ])
            );
            assert_eq!(row(ctx.host(), BUILDER), uncarried::OPAQUE_SOUND_TYPE);
            assert_eq!(register(ctx.runtime.host, PLAIN), omitted(&[]), "{id}");
        }
    }

    /// A template lends its hardness and the rest to a declaration that leaves them out.
    #[test]
    fn an_empty_builder_declares_the_builders_defaults() {
        let mut session = session(StdHost::new());
        let mut ctx = session.enter();
        prepare(ctx.runtime.host, PLAIN, &["LIT"], &[]);
        assert!(retain(&mut ctx, PLAIN, "IRON"));
        let (_, properties) = declaration(ctx.host(), PLAIN).unwrap();
        for (_, property, value) in DEFAULTS {
            assert_eq!(properties[property], value);
        }
        // Only a property the template lacks is added.
        let added: Vec<_> = properties
            .keys()
            .filter(|key| key.starts_with("state_property:"))
            .collect();
        assert_eq!(added, ["state_property:lit"]);
    }

    #[test]
    fn a_subclass_or_incomplete_state_set_never_gets_an_inert_door() {
        for marker in ["demo/Sliding#07", "demo/Stable#07", PLAIN] {
            let mut session = session(StdHost::new());
            let mut ctx = session.enter();
            prepare(ctx.runtime.host, marker, &[], &[]);
            if marker == PLAIN {
                ctx.runtime.host.block_state_properties.remove(marker);
            }
            assert!(!retain(&mut ctx, marker, "OAK"));
            assert!(declaration(ctx.host(), marker).is_none());
        }
    }

    #[test]
    fn an_unproved_door_keeps_nothing() {
        let kept = |change: &dyn Fn(&mut StdHost), block: &str, set_type: &str| {
            let mut session = session(StdHost::new());
            let mut ctx = session.enter();
            prepare(ctx.runtime.host, PLAIN, &[], &[]);
            change(ctx.runtime.host);
            let kept = retain(&mut ctx, block, set_type);
            assert_eq!(declaration(ctx.host(), PLAIN).is_some(), kept);
            kept
        };
        let edit = |host: &mut StdHost, edit: &dyn Fn(&mut BuilderSettings)| {
            edit(builder_row_mut(&mut host.block_property_builders, BUILDER).unwrap());
        };
        assert!(kept(&|_| {}, PLAIN, "OAK"));
        for set_type in ["COPPER", "GOLD", "STONE", "oak", ""] {
            assert!(!kept(&|_| {}, PLAIN, set_type), "{set_type}");
        }
        // No states, no JVM object, a class nothing holds.
        for block in [
            "net/minecraft/world/level/block/DoorBlock#08",
            "net/minecraft/world/level/block/DoorBlock#7",
            "demo/Absent#07",
        ] {
            assert!(!kept(&|_| {}, block, "OAK"), "{block}");
        }
        let unsettled = |host: &mut StdHost| host.install_game_mixins(GameMixins::Pending);
        assert!(!kept(&unsettled, PLAIN, "OAK"));
        let changes: [&dyn Fn(&mut BuilderSettings); 3] = [
            &|row| row.set_id(None),
            &|row| row.mark_unknown(facet::COLLISION),
            &|row| assert!(row.insert("noCollision".into(), "true".into())),
        ];
        for change in changes {
            assert!(!kept(&|host| edit(host, change), PLAIN, "OAK"));
        }
    }

    /// The constructor's own call, as the bridge dispatches it once the door is captured: how
    /// many calls it adds to the count.
    fn dispatch(host: &mut StdHost, block: &str) -> usize {
        let before = host.unknown_host_call_count();
        let set_type = Value::Ref(Some(format!("{SET_TYPE}/OAK")));
        let args = [set_type, Value::Ref(Some(BUILDER.into()))];
        host.invoke_instance(&member(CLASS, "<init>", CTOR), &object(block), &args)
            .unwrap();
        host.unknown_host_call_count() - before
    }

    /// The record of a direct door has all its constructor did, so nothing is left to count.
    /// Whatever the record or the declaration misses keeps the constructor counted.
    #[test]
    fn a_whole_doors_constructor_is_not_counted() {
        let counted = |settings: &[(&'static str, &str)], change: &dyn Fn(&mut StdHost)| {
            let mut session = session(StdHost::new());
            let mut ctx = session.enter();
            prepare(ctx.runtime.host, PLAIN, &[], settings);
            retain(&mut ctx, PLAIN, "OAK");
            change(ctx.runtime.host);
            dispatch(ctx.runtime.host, PLAIN)
        };
        assert_eq!(counted(&[("destroyTime", "3")], &|_| {}), 0);
        // No declaration says these of a door.
        assert_eq!(counted(&[("noCollision", "true")], &|_| {}), 1);
        assert_eq!(counted(&[("speedFactor", "0.4")], &|_| {}), 1);
        assert_eq!(counted(&[("randomTicks", "true")], &|_| {}), 1);
        let changes: [&dyn Fn(&mut StdHost); 5] = [
            // Never captured, or not whole any more.
            &|host| drop(host.block_property_builders.remove(PLAIN)),
            &|host| {
                host.unknown_block_state_definitions.insert(PLAIN.into());
            },
            &|host| {
                let own = Value::Host(host.jvm_block_owners[PLAIN].block.clone());
                host.forget_default(&own);
            },
            // A Mixin whose changes to the class nothing here knows.
            &|host| host.install_game_mixins(GameMixins::Pending),
            &|host| {
                let unread =
                    crate::runtime::item_fuel::tests::selection(&BTreeMap::new(), &[("demo/Unread", CLASS)]);
                host.install_game_mixins(GameMixins::Selected(unread.into()));
            },
        ];
        for (index, change) in changes.iter().enumerate() {
            assert_eq!(counted(&[], change), 1, "{index}");
        }
        // Another class's Mixin says nothing of a door.
        let elsewhere = |host: &mut StdHost| {
            let unread = crate::runtime::item_fuel::tests::selection(
                &BTreeMap::new(),
                &[("demo/Unread", "net/minecraft/world/level/Level")],
            );
            host.install_game_mixins(GameMixins::Selected(unread.into()));
        };
        assert_eq!(counted(&[], &elsewhere), 0);
    }

    /// The one Mixin read says nothing of a door that does not occlude. Its name on other content
    /// is any Mixin.
    #[test]
    fn a_culling_hint_leaves_a_door_that_does_not_occlude() {
        let row = |occludes: bool| {
            let mut row = BuilderSettings::default();
            assert!(occludes || row.insert("noOcclusion".into(), "true".into()));
            row
        };
        assert!(methods_kept(false, true, &row(false)));
        assert!(!methods_kept(false, true, &row(true)));
        assert!(!methods_kept(false, false, &row(false)));
        assert!(methods_kept(true, true, &row(true)));
        let mut unknown = row(false);
        unknown.mark_unknown(facet::OCCLUSION);
        assert!(!methods_kept(false, true, &unknown));

        let mut session = session(StdHost::new());
        let mut ctx = session.enter();
        prepare(ctx.runtime.host, PLAIN, &[], &[("noOcclusion", "true")]);
        let other = crate::runtime::item_fuel::tests::selection(&BTreeMap::new(), &[(CULLING.0, CLASS)]);
        ctx.runtime
            .host
            .install_game_mixins(GameMixins::Selected(other.into()));
        assert!(!ctx.read_on(CLASS, CULLING.0));
        retain(&mut ctx, PLAIN, "OAK");
        assert_eq!(dispatch(ctx.runtime.host, PLAIN), 1);
    }

    /// A mod's own door class is never declared as the vanilla door, so it stays counted.
    #[test]
    fn a_door_subclasss_constructor_stays_counted() {
        const OWN: &str = "demo/Sliding#07";
        let mut session = session(StdHost::new());
        let mut ctx = session.enter();
        prepare(ctx.runtime.host, OWN, &[], &[]);
        assert!(!retain(&mut ctx, OWN, "OAK"));
        assert_eq!(dispatch(ctx.runtime.host, OWN), 1);
        let ctor = member(CLASS, "<init>", CTOR);
        assert!(template_constructor(&ctor, &object(PLAIN)));
        assert!(!template_constructor(&ctor, &object(OWN)));
        // Text that spells an object's key is no object.
        assert!(!template_constructor(
            &ctor,
            &Value::Ref(Some(PLAIN.into()))
        ));
        let other = member(BLOCK_CLASS, "<init>", PROPS_CTOR);
        let block = object("net/minecraft/world/level/block/Block#07");
        assert!(!template_constructor(&other, &block));
    }
}

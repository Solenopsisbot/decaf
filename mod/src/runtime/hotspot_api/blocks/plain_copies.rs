//! What `BlockBehaviour$Properties.ofFullCopy` and `ofLegacyCopy` copy from a mod's own plain block.
//!
//! 26.3 (javap): `BlockBehaviour.<init>` keeps the builder it was handed (`properties`, offset
//! 110), and a copy reads the fields of that live builder, not what the constructor read. So the
//! copied values are known only when both are, and are the same:
//!
//! * the source is the very object the JVM built with `new Block(properties)`, of exactly that
//!   class. A subclass, a text that spells its key or another object of that key is not;
//! * its state definition was committed and is `Block`'s own empty one;
//! * no setting was left unknown, and the live builder still holds what the constructor read. One
//!   that was changed, dropped or collected proves nothing;
//! * the launch's selected Mixins leave a block its builder and the copied fields alone, and no
//!   builder was handed out or widened ([`StdHost::block_properties_exposed`]).
//!
//! Every other source stays unknown, as before. A copy takes no id, and what a declaration cannot
//! carry (map color, sound, instrument) stays an omission of the copy, counted at its own
//! registration. This is about the settings only: it declares no block, and a `StairBlock`,
//! `SlabBlock` or `WallBlock` built from the copy is still counted and undeclared.
use super::*;

impl StdHost {
    /// The settings a copy of `block` reads, when `block` is a mod's plain block and they are known
    /// (module docs).
    pub(crate) fn plain_copy_source(&self, block: &Value) -> Option<BuilderRow> {
        let Value::Host(handle) = block else {
            return None;
        };
        let marker = java_block(handle)?;
        let owner = self.jvm_block_owners.get(marker)?;
        let built = self.block_property_builders.get(marker)?;
        let serial = built.block_factory?.get() - 1;
        let live = self
            .block_property_builders
            .get(&format!("block/properties/{serial}"))?;
        (jar_object::key_class(marker) == Some(BLOCK_CLASS)
            && owner.vanilla_base == BLOCK_CLASS
            && owner.block.origin() == handle.origin()
            && self.known_jvm_definition(marker)
            && self
                .block_state_properties
                .get(marker)
                .is_some_and(BTreeMap::is_empty)
            && self
                .block_default_states
                .get(marker)
                .is_none_or(BTreeMap::is_empty)
            && built.id().is_some()
            // A copy never carries the color. It is an omission either way.
            && !built.unknown(!facet::MAP_COLOR)
            && built
                .iter()
                .all(|(setting, _)| facet::of_setting(setting) != 0)
            && live == built
            && !self.is_neoforge_game_classes()
            && !self.block_properties_exposed
            && self.plain_block_builder_kept()
            && self.copied_fields_kept())
        .then(|| built.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::GameMixins;

    const BLOCK: &str = "minecraft:block";
    const COPIED: &str = "Lnet/minecraft/world/level/block/state/BlockBehaviour;";
    const KEY: &str = "Lnet/minecraft/resources/ResourceKey;";
    const SOUND: &str = "Lnet/minecraft/world/level/block/SoundType;";
    const UNKNOWN: &str = "net/minecraft/core/Registry#register minecraft:block: BlockBehaviour$Properties settings the declaration carries are not known";

    type Step<'a> = (&'a str, &'a str, Vec<Value>);

    fn member(owner: &str, name: &str, descriptor: &str) -> MethodRef {
        MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        }
    }

    fn setter(name: &str, params: &str) -> MethodRef {
        member(
            BLOCK_PROPERTIES_CLASS,
            name,
            &format!("({params}){BLOCK_PROPERTIES_DESC}"),
        )
    }

    fn set(host: &mut StdHost, builder: &Value, (name, params, args): &Step<'_>) {
        Host::invoke_instance(host, &setter(name, params), builder, args).unwrap();
    }

    fn copy(host: &mut StdHost, factory: &str, source: &Value) -> Value {
        Host::invoke(host, &setter(factory, COPIED), std::slice::from_ref(source)).unwrap()
    }

    /// `new class(builder.setId(demo:plain))`, its state definition not committed yet.
    fn construct(host: &mut StdHost, class: &str, number: &str, builder: &Value) -> Value {
        let key = crate::runtime::host_ids::resource_key_named(BLOCK, "demo:plain");
        set(host, builder, &("setId", KEY, vec![key]));
        let block = Value::Host(HostRef::new(
            HostKind::JarObject,
            format!("{class}#{number}"),
        ));
        Host::invoke_instance(
            host,
            &member(BLOCK_CLASS, "<init>", PROPS_CTOR),
            &block,
            std::slice::from_ref(builder),
        )
        .unwrap();
        block
    }

    /// Commit the empty definition of `block`, as the bridge does after its constructor.
    fn commit(host: &mut StdHost, block: &Value) {
        let Value::Host(handle) = block else {
            panic!("no object")
        };
        let plan = BlockDeclaration {
            owner: handle.clone(),
            vanilla_base: BLOCK_CLASS.to_owned(),
            inherits_getter: true,
            register_hook: false,
            conditional_property: None,
            guarded_unknown: false,
            fields: Vec::new(),
        };
        assert!(plan.finish(host, &[]));
    }

    /// A committed plain block built from `of()` and `steps`, with its builder.
    fn plain(host: &mut StdHost, steps: &[Step<'_>]) -> (Value, Value) {
        let builder = Host::invoke(host, &setter("of", ""), &[]).unwrap();
        for step in steps {
            set(host, &builder, step);
        }
        let block = construct(host, BLOCK_CLASS, "07", &builder);
        commit(host, &block);
        (block, builder)
    }

    fn strength() -> Step<'static> {
        ("strength", "FF", vec![Value::Float(1.5), Value::Float(6.0)])
    }

    fn row<'a>(host: &'a StdHost, builder: &Value) -> &'a BuilderSettings {
        &host.block_property_builders[expect_ref(builder).unwrap()]
    }

    fn register(host: &mut StdHost, block: &Value) -> Option<RegistryDeclaration> {
        let method = member(
            "net/minecraft/core/Registry",
            "register",
            "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/ResourceKey;Ljava/lang/Object;)Ljava/lang/Object;",
        );
        let args = [
            crate::runtime::host_registry::registry(BLOCK),
            crate::runtime::host_ids::resource_key_named(BLOCK, "demo:plain"),
            block.clone(),
        ];
        Host::invoke(host, &method, &args).unwrap();
        host.registrations().last().unwrap().declaration.clone()
    }

    fn counts(host: &StdHost) -> BTreeMap<String, usize> {
        host.unknown_host_calls().into_iter().collect()
    }

    /// Both factories read the source's fields. `ofLegacyCopy` leaves out `jumpFactor` (javap),
    /// and neither copies the id.
    #[test]
    fn a_copy_of_an_unchanged_plain_block_holds_its_settings() {
        let mut host = StdHost::new();
        let (block, builder) = plain(
            &mut host,
            &[
                strength(),
                ("requiresCorrectToolForDrops", "", vec![]),
                ("friction", "F", vec![Value::Float(0.8)]),
                ("speedFactor", "F", vec![Value::Float(0.4)]),
                ("jumpFactor", "F", vec![Value::Float(0.5)]),
                ("noCollision", "", vec![]),
                ("randomTicks", "", vec![]),
                ("sound", SOUND, vec![Value::Ref(Some("sound/stone".into()))]),
            ],
        );
        let settings = [
            ("destroyTime", "1.5"),
            ("explosionResistance", "6"),
            ("friction", "0.8"),
            ("jumpFactor", "0.5"),
            ("noCollision", "true"),
            ("noOcclusion", "true"),
            ("randomTicks", "true"),
            ("requiresCorrectToolForDrops", "true"),
            ("speedFactor", "0.4"),
        ];
        for factory in ["ofFullCopy", "ofLegacyCopy"] {
            let copied = copy(&mut host, factory, &block);
            assert_ne!(copied, builder);
            let expected: Vec<_> = settings
                .into_iter()
                .filter(|(setting, _)| factory == "ofFullCopy" || *setting != "jumpFactor")
                .collect();
            let held = row(&host, &copied);
            let actual: Vec<_> = held
                .iter()
                .map(|(setting, text)| (setting, text.as_str()))
                .collect();
            assert_eq!(actual, expected, "{factory}");
            assert_eq!(held.unknown_bits(), 0, "{factory}");
            assert_eq!(held.uncarried(), uncarried::OPAQUE_SOUND_TYPE, "{factory}");
            assert!(held.id().is_none(), "{factory}");
            // The copy is a builder of its own.
            set(
                &mut host,
                &copied,
                &("strength", "F", vec![Value::Float(9.0)]),
            );
            assert_eq!(row(&host, &builder).get("destroyTime").unwrap(), "1.5");
            assert!(host.plain_copy_source(&block).is_some(), "{factory}");
        }
        assert_eq!(host.unknown_host_call_count(), 0);
    }

    /// Stoneworks: a plain block copied from stone, and a block copied from that one. The second
    /// declares stone's values, and its own registration counts what was copied but not carried.
    #[test]
    fn a_chain_of_copies_keeps_its_values_and_its_omissions() {
        let stone = crate::runtime::game_object::server_value("game/block/minecraft:stone".into());
        let mut host = StdHost::new();
        let first = copy(&mut host, "ofFullCopy", &stone);
        let first = construct(&mut host, BLOCK_CLASS, "07", &first);
        commit(&mut host, &first);
        let second = copy(&mut host, "ofLegacyCopy", &first);
        let second = construct(&mut host, BLOCK_CLASS, "08", &second);
        commit(&mut host, &second);
        assert!(host.plain_copy_source(&second).is_some());
        assert_eq!(host.unknown_host_call_count(), 0);
        let Some(RegistryDeclaration::Block { properties, .. }) = register(&mut host, &second)
        else {
            panic!("no declaration")
        };
        let expected = [
            ("explosion_resistance", "6"),
            ("friction", "0.6"),
            ("hardness", "1.5"),
            ("requires_tool", "true"),
        ]
        .map(|(name, value)| (name.to_owned(), value.to_owned()));
        assert_eq!(properties, BTreeMap::from(expected));
        let omitted = ["mapColor", "instrument"].map(|setting| {
            let index = uncarried::block_setting(setting).trailing_zeros() as usize;
            (uncarried::BLOCK_KEYS[index].1.to_owned(), 1)
        });
        assert_eq!(counts(&host), BTreeMap::from(omitted));
    }

    /// The definition the real plan commits for `new Block(..)` is one the proof accepts.
    #[test]
    fn the_bridges_own_plan_commits_a_source() {
        let mut session = HostSession::new(
            NativeJar::default(),
            StdHost::new(),
            std::sync::Arc::new(Routes::default()),
        );
        let ctx = session.enter();
        let builder = Host::invoke(ctx.runtime.host, &setter("of", ""), &[]).unwrap();
        let block = construct(ctx.runtime.host, BLOCK_CLASS, "07", &builder);
        assert!(ctx.host().plain_copy_source(&block).is_none());
        let plan = ctx
            .block_declaration(
                BlockHooks::default(),
                &member(BLOCK_CLASS, "<init>", PROPS_CTOR),
                &block,
                std::slice::from_ref(&builder),
            )
            .unwrap();
        assert!(plan.finish(ctx.runtime.host, &[]));
        assert!(ctx.host().plain_copy_source(&block).is_some());
    }

    #[test]
    fn a_changed_or_unproved_source_is_not_copied() {
        type Change<'a> = &'a dyn Fn(&mut StdHost, &str, &Value);
        let edits: [(&str, Change<'_>); 14] = [
            ("a later setting", &|host, _, builder| {
                set(
                    host,
                    builder,
                    &("destroyTime", "F", vec![Value::Float(2.0)]),
                );
            }),
            ("a later omission", &|host, _, builder| {
                let sound = Value::Ref(Some("sound/stone".into()));
                set(host, builder, &("sound", SOUND, vec![sound]));
            }),
            ("a later unknown setter", &|host, _, builder| {
                set(host, builder, &("setFlammable", "", vec![]));
            }),
            ("a later id", &|host, _, builder| {
                set(host, builder, &("setId", KEY, vec![Value::Ref(None)]));
            }),
            ("a counted call given the builder", &|host, _, builder| {
                host.counted_call_reached(builder);
            }),
            ("a lost builder", &|host, _, builder| {
                host.block_property_builders
                    .remove(expect_ref(builder).unwrap());
            }),
            ("lost settings", &|host, marker, _| {
                host.block_property_builders.remove(marker);
            }),
            ("an unknown definition", &|host, marker, _| {
                host.unknown_block_state_definitions
                    .insert(marker.to_owned());
            }),
            ("a state property", &|host, marker, _| {
                let lit = StatePropertyInfo {
                    field: "LIT".into(),
                    kind: "boolean".into(),
                    values: vec!["true".into(), "false".into()],
                };
                host.block_state_properties
                    .get_mut(marker)
                    .unwrap()
                    .insert("lit".into(), lit);
            }),
            ("a stored default", &|host, marker, _| {
                host.block_default_states.insert(
                    marker.to_owned(),
                    BTreeMap::from([("lit".into(), "true".into())]),
                );
            }),
            ("another base", &|host, marker, _| {
                let owner = host.jvm_block_owners.get_mut(marker).unwrap();
                owner.vanilla_base = ENTITY_BASE.to_owned();
            }),
            ("no definition", &|host, marker, _| {
                host.jvm_block_owners.remove(marker);
            }),
            ("an unsettled selection", &|host, _, _| {
                host.install_game_mixins(GameMixins::Pending);
            }),
            ("another loader", &|host, _, _| {
                host.set_neoforge_game_classes_if_unset(true);
            }),
        ];
        for (name, edit) in edits {
            let mut host = StdHost::new();
            let (block, builder) = plain(&mut host, &[strength()]);
            assert!(host.plain_copy_source(&block).is_some(), "{name}");
            edit(&mut host, expect_ref(&block).unwrap(), &builder);
            assert!(host.plain_copy_source(&block).is_none(), "{name}");
        }

        // Writing the value it had changes nothing a copy reads.
        let mut host = StdHost::new();
        let (block, builder) = plain(&mut host, &[strength()]);
        set(&mut host, &builder, &strength());
        assert!(host.plain_copy_source(&block).is_some());

        // An unknown setter ahead of the constructor.
        let mut host = StdHost::new();
        let (block, _) = plain(&mut host, &[("setFlammable", "", vec![]), strength()]);
        assert!(host.plain_copy_source(&block).is_none());
    }

    /// The settings a changed source has now are not the ones its constructor read: the copy
    /// knows neither, and a block built from it is counted and undeclared.
    #[test]
    fn a_copy_of_a_changed_source_declares_nothing() {
        for factory in ["ofFullCopy", "ofLegacyCopy"] {
            let mut host = StdHost::new();
            let (block, builder) = plain(&mut host, &[strength()]);
            set(
                &mut host,
                &builder,
                &("destroyTime", "F", vec![Value::Float(2.0)]),
            );
            let copied = copy(&mut host, factory, &block);
            let every = facet::DESTROY_TIME | facet::EXPLOSION_RESISTANCE | facet::COLLISION;
            assert_eq!(row(&host, &copied).unknown_bits() & every, every);
            let made = construct(&mut host, BLOCK_CLASS, "08", &copied);
            commit(&mut host, &made);
            assert!(host.plain_copy_source(&made).is_none());
            assert_eq!(register(&mut host, &made), None, "{factory}");
            assert_eq!(counts(&host), BTreeMap::from([(UNKNOWN.to_owned(), 1)]));
        }
    }

    /// Only the object itself is a source, and only of exactly `Block`.
    #[test]
    fn another_object_or_class_is_not_a_source() {
        let mut host = StdHost::new();
        let (block, builder) = plain(&mut host, &[strength()]);
        let key = expect_ref(&block).unwrap().clone();
        let twin = Value::Host(HostRef::new(HostKind::JarObject, key.as_str()));
        for other in [twin, Value::Ref(Some(key)), builder, Value::Ref(None)] {
            assert!(host.plain_copy_source(&other).is_none(), "{other:?}");
        }
        for class in ["demo/OwnBlock", "net/minecraft/world/level/block/SlabBlock"] {
            let mut host = StdHost::new();
            let builder = Host::invoke(&mut host, &setter("of", ""), &[]).unwrap();
            let block = construct(&mut host, class, "07", &builder);
            commit(&mut host, &block);
            assert!(host.plain_copy_source(&block).is_none(), "{class}");
        }
    }

    /// A counted member that hands out a live builder, or a widened access of a builder's field,
    /// may have changed any builder. HotSpot spells a field with a `:` before its descriptor.
    #[test]
    fn an_exposed_builder_ends_every_copy() {
        let stone = crate::runtime::game_object::server_value("game/block/minecraft:stone".into());
        let handed = format!(":{BLOCK_PROPERTIES_DESC}");
        for (owner, name, descriptor, exposed) in [
            (BLOCK_CLASS, "properties", handed.as_str(), true),
            (BLOCK_CLASS, "properties", BLOCK_PROPERTIES_DESC, true),
            (BLOCK_PROPERTIES_CLASS, "destroyTime", ":F", true),
            (BLOCK_PROPERTIES_CLASS, "destroyTime", "F", true),
            (BLOCK_CLASS, "friction", ":F", false),
        ] {
            let mut host = StdHost::new();
            let (block, _) = plain(&mut host, &[strength()]);
            host.unknown_host_call(&member(owner, name, descriptor))
                .unwrap();
            for source in [
                host.plain_copy_source(&block).is_some(),
                host.vanilla_copy_source(&stone).is_some(),
            ] {
                assert_eq!(source, !exposed, "{owner}.{name}{descriptor}");
            }
        }
    }
}

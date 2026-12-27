//! Vanilla Minecraft 26.3 entity type ids, generated from the real server jar.
//! Captured by oracle/EntityTypesCapture.java after SharedConstants.tryDetectVersion(); Bootstrap.bootStrap();

#[rustfmt::skip]
pub(crate) const ENTITY_TYPES: &[&str] = &[
    "minecraft:mangrove_boat",
    "minecraft:dolphin",
    "minecraft:trident",
    "minecraft:acacia_boat",
    "minecraft:pale_oak_chest_boat",
    "minecraft:item_frame",
    "minecraft:breeze",
    "minecraft:jungle_boat",
    "minecraft:phantom",
    "minecraft:text_display",
    "minecraft:wither_skeleton",
    "minecraft:nautilus",
    "minecraft:piglin_brute",
    "minecraft:end_crystal",
    "minecraft:splash_potion",
    "minecraft:area_effect_cloud",
    "minecraft:camel_husk",
    "minecraft:frog",
    "minecraft:experience_orb",
    "minecraft:endermite",
    "minecraft:armadillo",
    "minecraft:tadpole",
    "minecraft:dark_oak_boat",
    "minecraft:arrow",
    "minecraft:bee",
    "minecraft:lingering_potion",
    "minecraft:cow",
    "minecraft:bamboo_raft",
    "minecraft:hopper_minecart",
    "minecraft:dark_oak_chest_boat",
    "minecraft:spider",
    "minecraft:command_block_minecart",
    "minecraft:small_fireball",
    "minecraft:painting",
    "minecraft:cod",
    "minecraft:interaction",
    "minecraft:snow_golem",
    "minecraft:fishing_bobber",
    "minecraft:polar_bear",
    "minecraft:zombie_nautilus",
    "minecraft:furnace_minecart",
    "minecraft:acacia_chest_boat",
    "minecraft:wandering_trader",
    "minecraft:experience_bottle",
    "minecraft:hoglin",
    "minecraft:pillager",
    "minecraft:rabbit",
    "minecraft:magma_cube",
    "minecraft:allay",
    "minecraft:bat",
    "minecraft:camel",
    "minecraft:player",
    "minecraft:blaze",
    "minecraft:llama",
    "minecraft:cherry_boat",
    "minecraft:piglin",
    "minecraft:chicken",
    "minecraft:mannequin",
    "minecraft:slime",
    "minecraft:panda",
    "minecraft:armor_stand",
    "minecraft:donkey",
    "minecraft:skeleton",
    "minecraft:parrot",
    "minecraft:ender_dragon",
    "minecraft:shulker_bullet",
    "minecraft:salmon",
    "minecraft:glow_item_frame",
    "minecraft:llama_spit",
    "minecraft:snowball",
    "minecraft:tnt",
    "minecraft:skeleton_horse",
    "minecraft:item",
    "minecraft:elder_guardian",
    "minecraft:strider",
    "minecraft:ominous_item_spawner",
    "minecraft:cherry_chest_boat",
    "minecraft:goat",
    "minecraft:fox",
    "minecraft:mule",
    "minecraft:jungle_chest_boat",
    "minecraft:fireball",
    "minecraft:giant",
    "minecraft:zombie_villager",
    "minecraft:silverfish",
    "minecraft:sheep",
    "minecraft:happy_ghast",
    "minecraft:firework_rocket",
    "minecraft:guardian",
    "minecraft:husk",
    "minecraft:cat",
    "minecraft:creaking",
    "minecraft:iron_golem",
    "minecraft:zombie_horse",
    "minecraft:sniffer",
    "minecraft:dragon_fireball",
    "minecraft:bamboo_chest_raft",
    "minecraft:item_display",
    "minecraft:tropical_fish",
    "minecraft:egg",
    "minecraft:ender_pearl",
    "minecraft:poplar_boat",
    "minecraft:witch",
    "minecraft:wither",
    "minecraft:spruce_chest_boat",
    "minecraft:eye_of_ender",
    "minecraft:falling_block",
    "minecraft:zoglin",
    "minecraft:creeper",
    "minecraft:stray",
    "minecraft:illusioner",
    "minecraft:pufferfish",
    "minecraft:wither_skull",
    "minecraft:oak_chest_boat",
    "minecraft:poplar_chest_boat",
    "minecraft:shulker",
    "minecraft:turtle",
    "minecraft:spectral_arrow",
    "minecraft:block_display",
    "minecraft:tnt_minecart",
    "minecraft:cave_spider",
    "minecraft:villager",
    "minecraft:wolf",
    "minecraft:birch_boat",
    "minecraft:spruce_boat",
    "minecraft:ocelot",
    "minecraft:vex",
    "minecraft:birch_chest_boat",
    "minecraft:cushion",
    "minecraft:pig",
    "minecraft:zombified_piglin",
    "minecraft:breeze_wind_charge",
    "minecraft:drowned",
    "minecraft:zombie",
    "minecraft:ghast",
    "minecraft:wind_charge",
    "minecraft:parched",
    "minecraft:copper_golem",
    "minecraft:pale_oak_boat",
    "minecraft:trader_llama",
    "minecraft:axolotl",
    "minecraft:evoker_fangs",
    "minecraft:bogged",
    "minecraft:mooshroom",
    "minecraft:ravager",
    "minecraft:mangrove_chest_boat",
    "minecraft:leash_knot",
    "minecraft:horse",
    "minecraft:spawner_minecart",
    "minecraft:evoker",
    "minecraft:marker",
    "minecraft:sulfur_cube",
    "minecraft:minecart",
    "minecraft:chest_minecart",
    "minecraft:oak_boat",
    "minecraft:warden",
    "minecraft:vindicator",
    "minecraft:glow_squid",
    "minecraft:enderman",
    "minecraft:lightning_bolt",
    "minecraft:squid",
];

pub(crate) const REGISTRY: &str = "minecraft:entity_type";
pub(crate) const KEY_OWNER: &str = "net/minecraft/world/entity/EntityTypeIds";

impl crate::runtime::StdHost {
    // EntityTypeIds.create passes a fresh withDefaultNamespace result to
    // ResourceKey.create. This class can run before the registry exists.
    pub(crate) fn entity_keys_exact(&self) -> bool {
        self.resource_keys.mode != crate::runtime::host_ref::KeyInterning::Unverified
            && self.neoforge_game_classes != Some(true)
            && [
                KEY_OWNER,
                "net/minecraft/core/registries/Registries",
                crate::runtime::host_ids::IDENTIFIER,
                crate::runtime::host_ids::RESOURCE_KEY,
                "net/minecraft/resources/ResourceKey$InternKey",
            ]
            .iter()
            .all(|owner| !self.entity_owner_hooked(owner))
    }

    // The registration class fails before bootstrap (game_event). Neither
    // EntityTypeIds nor the presence of a shim proves registration succeeded.
    pub(crate) fn vanilla_entities_ready(&self) -> bool {
        self.key_owner_initialized(crate::runtime::entity_builder::ENTITY_TYPES)
            && [
                crate::runtime::entity_builder::ENTITY_TYPES,
                "net/minecraft/core/registries/BuiltInRegistries",
                "net/minecraft/core/Registry",
                "net/minecraft/core/DefaultedMappedRegistry",
                "net/minecraft/core/MappedRegistry",
                "net/minecraft/core/Holder$Reference",
            ]
            .iter()
            .all(|owner| !self.entity_owner_hooked(owner))
            && self.entity_products_distinct()
    }

    /// Whether each `EntityTypes` field holds its own object with `Object`'s equality, when the
    /// registry classes are edited. It says nothing about keys, holders, lookups or settings.
    ///
    /// * The value: 26.3 `EntityTypes.register` returns `Registry.register`'s result, which is
    ///   its argument (the holder is popped), which `EntityType$Builder.build` allocated in
    ///   that call. An edit of `BuiltInRegistries`, `MappedRegistry` or `Holder$Reference` can
    ///   make this throw. It cannot choose the reference the field gets.
    /// * That it did not throw: either side's `Main` reaches the entrypoint hook only after
    ///   `Bootstrap.bootStrap`, whose body reads `EntityTypes.PLAYER`. That read throws unless
    ///   the class is initialized. The body is skipped only after an earlier call, which
    ///   [`crate::runtime::Selection::prove_bootstrap`] and the call counter exclude. The client's hook
    ///   is in `Minecraft.<init>`, so its answer starts with its entrypoints
    ///   ([`crate::runtime::StdHost::bootstrap_completed`]).
    pub(crate) fn entity_constants_ready(&self) -> bool {
        self.neoforge_game_classes != Some(true)
            && !self.static_keys.pre_launch
            && self.key_owner_initialized(crate::runtime::entity_builder::ENTITY_TYPES)
            && !self.entity_owner_hooked(crate::runtime::entity_builder::ENTITY_TYPES)
            && self.entity_products_distinct()
            && self.bootstrap_completed()
    }
}

/// A captured registry entry already has a key and an object. Refuse
/// overwrites and aliases before either registration path can bind them.
pub(crate) fn registration_conflict(id: &str, value: &crate::runtime::Value) -> bool {
    ENTITY_TYPES.contains(&id)
        || matches!(value, crate::runtime::Value::Host(h) if h.kind() == crate::runtime::HostKind::GameRegistryObject
            && h.key().starts_with("game/entity_type/"))
}

pub(crate) fn handle(id: &str) -> Option<crate::runtime::Value> {
    crate::runtime::HostRef::vanilla_entity_type(id).map(crate::runtime::Value::Host)
}

/// Verified with javap -c -p on both 26.3 initializers. Each EntityTypeIds
/// field calls create with the lowercase path. EntityTypes stores register's
/// result for that same key in its namesake field (161 of 161).
fn field_id(name: &str) -> Option<&'static str> {
    if !name
        .bytes()
        .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
    {
        return None;
    }
    ENTITY_TYPES.iter().copied().find(|id| {
        id.strip_prefix("minecraft:")
            .is_some_and(|path| path.eq_ignore_ascii_case(name))
    })
}

pub(crate) fn static_field(
    host: &mut crate::runtime::StdHost,
    r: &crate::runtime::MethodRef,
) -> Option<Result<crate::runtime::Value, crate::runtime::NativeError>> {
    match (r.owner.as_str(), r.descriptor.as_str()) {
        (crate::runtime::entity_builder::ENTITY_TYPES, "Lnet/minecraft/world/entity/EntityType;") => {
            let id = field_id(&r.name)?;
            if host.vanilla_entities_ready() {
                return Some(Ok(handle(id)?));
            }
            if host.entity_constants_ready() {
                return Some(Ok(crate::runtime::Value::Host(crate::runtime::HostRef::entity_constant(id)?)));
            }
            Some(host.unknown_host_call(r))
        }
        (KEY_OWNER, "Lnet/minecraft/resources/ResourceKey;") => {
            let id = field_id(&r.name)?;
            if !host.entity_keys_exact() {
                return Some(host.unknown_host_call(r));
            }
            let key = crate::runtime::host_ids::resource_key_named(REGISTRY, id);
            host.observe_key_static(&key);
            Some(Ok(key))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::{
        Host, HostKind, HostRef, MethodRef, NativeError, StdHost, Value, host_ids, host_optional,
        host_registry,
    };

    const OWNER: &str = "net/minecraft/world/entity/EntityTypes";
    const DESC: &str = "Lnet/minecraft/world/entity/EntityType;";
    fn member(owner: &str, name: &str, descriptor: &str) -> MethodRef {
        MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        }
    }

    const KEY: &str = "Lnet/minecraft/resources/ResourceKey;";

    fn reverse(host: &mut StdHost, entity: &Value) -> Result<Value, NativeError> {
        host.invoke_instance(
            &member(
                "net/minecraft/core/Registry",
                "getKey",
                "(Ljava/lang/Object;)Lnet/minecraft/resources/Identifier;",
            ),
            &host_registry::registry(REGISTRY),
            std::slice::from_ref(entity),
        )
    }

    fn reference(value: &Value) -> &HostRef {
        let Value::Host(handle) = value else {
            panic!("expected handle")
        };
        handle
    }

    #[test]
    fn vanilla_entity_keys_keep_only_the_live_pre_launch_generation() {
        for explicit in [false, true] {
            let mut host = StdHost::new().with_strict_unknown_host_calls();
            host.set_resource_key_pre_launch(true);
            let frog = member(OWNER, "FROG", DESC);
            let field = member(KEY_OWNER, "FROG", KEY);
            let key = host_ids::resource_key_named(REGISTRY, "minecraft:frog");
            let old = host_ids::identifier_of_text("frog");
            drop(host.bind_resource_key(key.clone(), None, &old));
            let first = host_ids::identifier_of_text("frog");
            let name = host_ids::identifier_of_text(REGISTRY);
            let parent = host.bind_resource_key(
                host_ids::resource_key_named("minecraft:item", REGISTRY),
                None,
                &name,
            );
            let live = host.bind_resource_key(key.clone(), Some(&parent), &first);
            assert!(!host.is_strongly_reachable_handle(reference(&live)));
            assert!(matches!(
                host.get_static(&frog),
                Err(NativeError::UnknownHostCall(_))
            ));
            assert!(!host.key_owner_initialized(KEY_OWNER));
            if explicit {
                host.get_static(&member(KEY_OWNER, "TADPOLE", KEY)).unwrap();
                assert!(host.is_strongly_reachable_handle(reference(&live)));
                assert!(!host.key_owner_initialized(OWNER));
            }
            host.set_resource_key_pre_launch(false);
            drop(live);
            assert!(host.is_strongly_reachable_handle(reference(&key)));
            assert!(!host.is_strongly_reachable_handle(reference(&old)));
            let read = host.get_static(&field).unwrap();
            let entity = host.get_static(&frog).unwrap();
            let actual = reverse(&mut host, &entity).unwrap();
            assert_eq!(reference(&actual).origin(), reference(&first).origin());
            assert_eq!(
                reference(&host.key_registry_name(&read).unwrap()).origin(),
                reference(&name).origin()
            );
            assert_eq!(host.unknown_host_call_count(), 1);
        }
    }

    #[test]
    fn vanilla_entity_key_identity_requires_verified_owners() {
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        let frog = host.get_static(&member(OWNER, "FROG", DESC)).unwrap();
        let field = member(KEY_OWNER, "FROG", KEY);
        let key = host.get_static(&field).unwrap();
        let first = reverse(&mut host, &frog).unwrap();
        host.install_game_mixins(crate::runtime::GameMixins::Pending);
        assert!(matches!(
            reverse(&mut host, &frog),
            Err(NativeError::UnknownHostCall(_))
        ));
        assert!(matches!(
            host.get_static(&field),
            Err(NativeError::UnknownHostCall(_))
        ));
        assert!(!host.is_strongly_reachable_handle(reference(&key)));
        host.install_game_mixins(crate::runtime::GameMixins::Absent);
        assert_eq!(
            reference(&reverse(&mut host, &frog).unwrap()).origin(),
            reference(&first).origin()
        );

        for owner in [
            KEY_OWNER,
            OWNER,
            "net/minecraft/core/MappedRegistry",
            host_ids::IDENTIFIER,
        ] {
            let mut host = StdHost::new().with_strict_unknown_host_calls();
            host.set_launch_mixin_decisions(crate::runtime::mixin_plugins::LaunchMixinDecisions::default());
            let mut selection = crate::runtime::Selection::default();
            selection.mark_incomplete(&[owner.to_owned()].into());
            host.install_game_mixins(crate::runtime::GameMixins::Selected(selection.into()));
            assert!(matches!(
                reverse(&mut host, &frog),
                Err(NativeError::UnknownHostCall(_))
            ));
            assert!(host.registered_locations.is_empty());
        }
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        host.use_jvm_resource_keys(false);
        assert!(matches!(
            reverse(&mut host, &frog),
            Err(NativeError::UnknownHostCall(_))
        ));
        assert!(matches!(
            host.get_static(&field),
            Err(NativeError::UnknownHostCall(_))
        ));
        assert!(!host.is_strongly_reachable_handle(reference(&key)));
        assert!(!host.observe_key_class_initialization(KEY_OWNER));
        assert!(host.registered_locations.is_empty());
    }

    const TYPE: &str = "net/minecraft/world/entity/EntityType";
    const MAPPED: &str = "net/minecraft/core/MappedRegistry";

    /// A pack of one class whose constant pool holds `texts`. That is all the scan reads of a
    /// class that names no array.
    fn pack(texts: &[&str]) -> crate::runtime::PackScan {
        let mut class = vec![0xca, 0xfe, 0xba, 0xbe, 0, 0, 0, 69];
        class.extend(u16::try_from(texts.len() + 1).unwrap().to_be_bytes());
        for text in texts {
            class.push(1);
            class.extend(u16::try_from(text.len()).unwrap().to_be_bytes());
            class.extend(text.as_bytes());
        }
        let mut scan = crate::runtime::PackScan::new(Vec::new());
        scan.add("demo/Mod.class", &class);
        scan
    }

    /// A server launch in which one Mixin that cannot be read edits every one of `targets`.
    fn edited(targets: &[&str], scan: &crate::runtime::PackScan) -> StdHost {
        launched(targets, None, scan)
    }

    /// [`edited`], with one more row of the launch's decisions. The selection is installed last:
    /// decisions that change under it leave it pending, which counts whatever the row says.
    fn launched(targets: &[&str], open: Option<&str>, scan: &crate::runtime::PackScan) -> StdHost {
        let edit = "demo/Edit";
        let mut host = StdHost::new()
            .with_environment_type("SERVER")
            .with_strict_unknown_host_calls();
        let mut decisions = vec![format!("{edit}\t1\t{}", targets.join(","))];
        decisions.extend(open.map(str::to_owned));
        host.set_launch_mixin_decisions(crate::runtime::LaunchMixinDecisions::parse(&decisions).unwrap());
        let targets = targets.iter().map(|t| (*t).to_owned()).collect();
        let rows = [(edit.to_owned(), targets)].into();
        let mut selection = crate::runtime::Selection::build(&rows, vec![], &|_| None);
        let _ = selection.prove_bootstrap(scan);
        host.install_game_mixins(crate::runtime::GameMixins::Selected(selection.into()));
        host
    }

    fn counted<T: std::fmt::Debug>(answer: Result<T, NativeError>) {
        assert!(
            matches!(answer, Err(NativeError::UnknownHostCall(_))),
            "{answer:?}"
        );
    }

    // On the real 26.3 classes, a MappedRegistry edit that loses the reverse lookup leaves
    // FROG and TADPOLE two objects, and Set.of accepts them. Registry.getKey and
    // EntityType.getKey then answer minecraft:pig for both. An edit of the forward lookup
    // makes getValue(frog) another object than FROG.
    #[test]
    fn edited_registries_leave_entity_fields_their_identity_only() {
        let registries = [
            "net/minecraft/core/registries/BuiltInRegistries",
            MAPPED,
            "net/minecraft/core/Holder$Reference",
        ];
        let mut host = edited(&registries, &pack(&["demo/Mod"]));
        let mut read = |name: &str| host.get_static(&member(OWNER, name, DESC)).unwrap();
        let (key, tadpole, frog) = (read("FROG"), read("TADPOLE"), read("FROG"));
        assert!(reference(&frog).is_entity_constant() && reference(&frog).canonical());
        assert!(!reference(&frog).is_vanilla_entity_type());
        assert_eq!(reference(&key).same_object(reference(&frog)), Some(true));
        assert_eq!(
            reference(&tadpole).same_object(reference(&frog)),
            Some(false)
        );
        assert_eq!(host.unknown_host_call_count(), 0);

        counted(reverse(&mut host, &frog));
        let get_key = member(
            TYPE,
            "getKey",
            "(Lnet/minecraft/world/entity/EntityType;)Lnet/minecraft/resources/Identifier;",
        );
        counted(host.invoke(&get_key, std::slice::from_ref(&frog)));
        for (name, descriptor) in [
            (
                "getValue",
                "(Lnet/minecraft/resources/Identifier;)Ljava/lang/Object;",
            ),
            (
                "getOptional",
                "(Lnet/minecraft/resources/Identifier;)Ljava/util/Optional;",
            ),
            (
                "get",
                "(Lnet/minecraft/resources/Identifier;)Ljava/util/Optional;",
            ),
        ] {
            counted(host.invoke_instance(
                &member("net/minecraft/core/DefaultedRegistry", name, descriptor),
                &host_registry::registry(REGISTRY),
                &[host_ids::identifier_of_text("minecraft:frog")],
            ));
        }
        // A registry entry kept from another producer. Different ids do not make it another
        // object than the field's, and its own key is not proven either.
        for id in ["minecraft:frog", "minecraft:tadpole"] {
            let entry = handle(id).unwrap();
            assert_eq!(reference(&frog).same_object(reference(&entry)), None);
            assert_eq!(reference(&entry).same_object(reference(&frog)), None);
            counted(host.invoke(&get_key, &[entry]));
        }
    }

    #[test]
    fn entity_fields_count_while_value_or_completion_is_open() {
        let quiet = pack(&["demo/Mod"]);
        let frog = member(OWNER, "FROG", DESC);
        let start = member("net/minecraft/server/Bootstrap", "bootStrap", "()V");
        assert!(edited(&[MAPPED], &quiet).get_static(&frog).is_ok());
        // An unreadable edit may do anything to its target. Each of these chooses the field's
        // object, its equality, or whether reaching the entrypoints proves initialization.
        for owner in [
            OWNER,
            TYPE,
            "net/minecraft/world/entity/EntityType$Builder",
            "net/minecraft/core/Registry",
            "net/minecraft/server/Bootstrap",
            "net/minecraft/server/Main",
        ] {
            counted(edited(&[MAPPED, owner], &quiet).get_static(&frog));
        }
        // A first bootstrap that failed leaves isBootstrapped set. Main's own call then
        // returns, and FROG throws NoClassDefFoundError.
        for scan in [
            pack(&["net/minecraft/server/Bootstrap", "bootStrap"]),
            pack(&["bootStrap", "net.minecraft.server.Bootstrap"]),
            crate::runtime::PackScan::new(Vec::new()),
        ] {
            counted(edited(&[MAPPED], &scan).get_static(&frog));
        }
        // A pack may name the class for another member (REI and ModernFix do).
        let log = pack(&["net/minecraft/server/Bootstrap", "realStdoutPrintln"]);
        assert!(edited(&[MAPPED], &log).get_static(&frog).is_ok());
        let mut called = edited(&[MAPPED], &quiet);
        counted(called.invoke(&start, &[]));
        counted(called.get_static(&frog));

        let mut early = edited(&[MAPPED], &quiet);
        early.set_resource_key_pre_launch(true);
        counted(early.get_static(&frog));
        let mut client = edited(&[MAPPED], &quiet).with_environment_type("CLIENT");
        counted(client.get_static(&frog));
        let mut pending = edited(&[MAPPED], &quiet);
        pending.install_game_mixins(crate::runtime::GameMixins::Pending);
        counted(pending.get_static(&frog));
        for row in ["*\tglobal", "?\tnet/minecraft/server/Main"] {
            counted(launched(&[MAPPED], Some(row), &quiet).get_static(&frog));
        }
        // An open target that no step of the proof reads leaves the answer.
        let level = Some("?\tnet/minecraft/world/level/Level");
        assert!(launched(&[MAPPED], level, &quiet).get_static(&frog).is_ok());
    }

    /// ServerCore 1.5.21's `main` entrypoint on a client: `BreedingCap.<clinit>` reads FROG,
    /// TADPOLE and FROG and hands the last two to `Set.of`, which calls `equals`. The registry
    /// is edited, so the keys stay counted.
    #[test]
    fn client_entity_fields_answer_from_the_first_entrypoint_on() {
        const MAIN: &str = "net/minecraft/client/main/Main";
        let quiet = pack(&["demo/Mod"]);
        let frog = member(OWNER, "FROG", DESC);
        let client = |targets: &[&str], scan: &crate::runtime::PackScan| {
            edited(targets, scan).with_environment_type("CLIENT")
        };
        let mut host = client(&[MAPPED], &quiet);
        counted(host.get_static(&frog));
        assert_eq!(host.unknown_host_call_count(), 1);
        host.begin_client_entrypoints();
        for _ in 0..2 {
            let mut read = |name: &str| host.get_static(&member(OWNER, name, DESC)).unwrap();
            let (key, tadpole, frog) = (read("FROG"), read("TADPOLE"), read("FROG"));
            assert!(reference(&tadpole).is_entity_constant());
            assert_eq!(reference(&key).same_object(reference(&frog)), Some(true));
            assert_eq!(
                reference(&tadpole).same_object(reference(&frog)),
                Some(false)
            );
            assert_eq!(host.unknown_host_call_count(), 1);
            // The object stays the field's after the entrypoints.
            host.finish_client_entrypoints();
        }
        let value = host.get_static(&frog).unwrap();
        counted(reverse(&mut host, &value));

        // Each premise, taken away alone.
        let running = |mut host: StdHost| {
            host.begin_client_entrypoints();
            host
        };
        for owner in [
            OWNER,
            TYPE,
            "net/minecraft/world/entity/EntityType$Builder",
            "net/minecraft/core/Registry",
            "net/minecraft/server/Bootstrap",
            MAIN,
        ] {
            counted(running(client(&[MAPPED, owner], &quiet)).get_static(&frog));
        }
        let server_main = "net/minecraft/server/Main";
        assert!(
            running(client(&[MAPPED, server_main], &quiet))
                .get_static(&frog)
                .is_ok()
        );
        for scan in [
            pack(&["net/minecraft/server/Bootstrap", "bootStrap"]),
            crate::runtime::PackScan::new(Vec::new()),
        ] {
            counted(running(client(&[MAPPED], &scan)).get_static(&frog));
        }
        let start = member("net/minecraft/server/Bootstrap", "bootStrap", "()V");
        let mut called = running(client(&[MAPPED], &quiet));
        counted(called.invoke(&start, &[]));
        counted(called.get_static(&frog));
        let mut early = running(client(&[MAPPED], &quiet));
        early.set_resource_key_pre_launch(true);
        counted(early.get_static(&frog));
        let mut pending = running(client(&[MAPPED], &quiet));
        pending.install_game_mixins(crate::runtime::GameMixins::Pending);
        counted(pending.get_static(&frog));
        let open = launched(&[MAPPED], Some("?\tnet/minecraft/client/main/Main"), &quiet);
        counted(running(open.with_environment_type("CLIENT")).get_static(&frog));
    }

    #[test]
    fn vanilla_entity_type_fields_match_captured_registry_entries() {
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        let registry = host_registry::registry("minecraft:entity_type");
        let read = member(
            "net/minecraft/core/DefaultedMappedRegistry",
            "getOptional",
            "(Lnet/minecraft/resources/Identifier;)Ljava/util/Optional;",
        );
        let mut unique = std::collections::HashSet::new();
        for &id in ENTITY_TYPES {
            let name = id.strip_prefix("minecraft:").unwrap().to_ascii_uppercase();
            let result = host.get_static(&member(OWNER, &name, DESC));
            assert!(
                matches!(&result, Ok(Value::Host(field)) if field.key() == format!("game/entity_type/{id}")),
                "wrong field for {name}: {result:?}"
            );
            let Ok(Value::Host(field)) = result else {
                unreachable!()
            };
            assert!(field.is_vanilla_entity_type() && field.canonical());
            assert_eq!(field.class(), None);
            assert_eq!(
                field.declared_types(),
                &["net/minecraft/world/entity/EntityType"]
            );
            assert!(unique.insert(field.key().to_owned()));
            let result = host
                .invoke_instance(&read, &registry, &[host_ids::identifier_of_text(id)])
                .unwrap();
            let Some(Value::Host(lookup)) = host_optional::optional_present(&result) else {
                panic!("missing {id}");
            };
            assert!(lookup.is_vanilla_entity_type());
            assert_eq!(field.same_object(&lookup), Some(true));

            // A factory after the field read must lose even before getKey.
            let late = host
                .invoke(
                    &member(
                        host_ids::IDENTIFIER,
                        "parse",
                        "(Ljava/lang/String;)Lnet/minecraft/resources/Identifier;",
                    ),
                    &[Value::Ref(Some(id.to_owned()))],
                )
                .unwrap();
            let key = host
                .invoke(
                    &member(
                        host_ids::RESOURCE_KEY,
                        "create",
                        crate::runtime::hotspot_api::RESOURCE_KEY_CREATE,
                    ),
                    &[host_ids::registry_key_of(REGISTRY), late.clone()],
                )
                .unwrap();
            let location = host.key_location(&key).unwrap();
            assert_eq!(
                reference(&location).same_object(reference(&late)),
                Some(false)
            );
            let declared = host.get_static(&member(KEY_OWNER, &name, KEY)).unwrap();
            assert_eq!(key, declared);
            for entity in [Value::Host(field), Value::Host(lookup)] {
                let result = reverse(&mut host, &entity).unwrap();
                assert_eq!(
                    reference(&location).same_object(reference(&result)),
                    Some(true)
                );
            }
            assert!(host.is_strongly_reachable_handle(reference(&location)));
            assert!(!host.is_strongly_reachable_handle(reference(&late)));
        }
        assert_eq!(unique.len(), 161);
        assert_eq!(host.unknown_host_call_count(), 0);
    }

    #[test]
    fn vanilla_entity_type_registrations_preserve_the_bijection() {
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        let registry = host_registry::registry(REGISTRY);
        let reg = "net/minecraft/core/Registry";
        let frog = host.get_static(&member(OWNER, "FROG", DESC)).unwrap();
        let tadpole = host.get_static(&member(OWNER, "TADPOLE", DESC)).unwrap();
        let supplied = Value::Host(HostRef::new(
            HostKind::JarObject,
            "net/minecraft/world/entity/EntityType#31",
        ));
        // Same handle text, separate allocations. An earlier observation
        // outside the entity registry must not block the final valid pair.
        let registered = Value::Host(HostRef::new(
            HostKind::JarObject,
            "net/minecraft/world/entity/EntityType#31",
        ));
        host.record_observed_registry("demo:other", "demo:unused".into(), supplied.clone());
        host.record_observed_registry(REGISTRY, "demo:used".into(), registered.clone());
        let rows = host.registrations().to_vec();
        let mut counted = 0;
        for (id, value) in [
            ("minecraft:frog", &supplied),
            ("minecraft:frog", &tadpole),
            ("demo:alias", &frog),
            ("demo:used", &supplied),
            ("demo:unused", &registered),
        ] {
            let identifier = host_ids::identifier_of_text(id);
            let key = host_ids::resource_key_named(REGISTRY, id);
            let text = Value::Ref(Some(id.strip_prefix("minecraft:").unwrap_or(id).to_owned()));
            for (method, descriptor, argument) in [
                (
                    "register",
                    "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/Identifier;Ljava/lang/Object;)Ljava/lang/Object;",
                    &identifier,
                ),
                (
                    "register",
                    "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/ResourceKey;Ljava/lang/Object;)Ljava/lang/Object;",
                    &key,
                ),
                (
                    "register",
                    "(Lnet/minecraft/core/Registry;Ljava/lang/String;Ljava/lang/Object;)Ljava/lang/Object;",
                    &text,
                ),
                (
                    "registerForHolder",
                    "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/Identifier;Ljava/lang/Object;)Lnet/minecraft/core/Holder$Reference;",
                    &identifier,
                ),
                (
                    "registerForHolder",
                    "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/ResourceKey;Ljava/lang/Object;)Lnet/minecraft/core/Holder$Reference;",
                    &key,
                ),
            ] {
                let call = member(reg, method, descriptor);
                assert!(
                    matches!(host.invoke(&call, &[registry.clone(), argument.clone(), value.clone()]),
                    Err(NativeError::UnknownHostCall(ref observed)) if *observed == call)
                );
                counted += 1;
                assert_eq!(host.unknown_host_call_count(), counted);
                assert_eq!(host.registrations(), rows);
            }
            let call = member(
                "net/minecraft/core/MappedRegistry",
                "register",
                "(Lnet/minecraft/resources/ResourceKey;Ljava/lang/Object;Lnet/minecraft/core/RegistrationInfo;)Lnet/minecraft/core/Holder$Reference;",
            );
            assert!(
                matches!(host.invoke_instance(&call, &registry, &[key, value.clone(),
                Value::Ref(Some("registration/experimental".into()))]),
                Err(NativeError::UnknownHostCall(ref observed)) if *observed == call)
            );
            counted += 1;
            assert_eq!(host.unknown_host_call_count(), counted);
            assert_eq!(host.registrations(), rows);
        }
        let forward = member(
            reg,
            "getValue",
            "(Lnet/minecraft/resources/Identifier;)Ljava/lang/Object;",
        );
        let reverse = member(
            reg,
            "getKey",
            "(Ljava/lang/Object;)Lnet/minecraft/resources/Identifier;",
        );
        let id = host_ids::identifier_of_text("minecraft:frog");
        assert_eq!(
            host.invoke_instance(&forward, &registry, std::slice::from_ref(&id))
                .unwrap(),
            frog
        );
        assert_eq!(
            host.invoke_instance(&reverse, &registry, std::slice::from_ref(&frog))
                .unwrap(),
            id
        );
        // A refused write must consume neither its free id nor its free product.
        let register = member(
            reg,
            "registerForHolder",
            "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/Identifier;Ljava/lang/Object;)Lnet/minecraft/core/Holder$Reference;",
        );
        host.invoke(
            &register,
            &[
                registry,
                host_ids::identifier_of_text("demo:unused"),
                supplied,
            ],
        )
        .unwrap();
        assert_eq!(host.registrations().len(), rows.len() + 1);
        assert_eq!(host.registrations().last().unwrap().id, "demo:unused");
        assert_eq!(host.unknown_host_call_count(), 30);
    }

    #[test]
    fn vanilla_entity_type_fields_reject_unproven_reads() {
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        for invalid in [
            member(OWNER, "frog", DESC),
            member(OWNER, "FROG", "Ljava/lang/Object;"),
            member(OWNER, "FROG_VARIANT", DESC),
            member("net/minecraft/world/entity/EntityTypeIds", "FROG", DESC),
        ] {
            assert!(matches!(
                host.get_static(&invalid),
                Err(NativeError::UnknownHostCall(_))
            ));
        }
        let registry = host_registry::registry("minecraft:entity_type");
        let forged = HostRef::new(
            HostKind::GameRegistryObject,
            "game/entity_type/minecraft:frog",
        );
        assert!(!forged.is_vanilla_entity_type());
        assert!(forged.declared_types().is_empty());
        let real = HostRef::vanilla_entity_type("minecraft:frog").unwrap();
        let decoded = HostRef::decode(&real.encode()).unwrap();
        let ty = "net/minecraft/world/entity/EntityType";
        let hierarchy = crate::runtime::host_ref::JdkHierarchy;
        assert_eq!(real.instance_of(ty, &hierarchy), Some(true));
        for unproven in [&forged, &decoded] {
            assert!(!unproven.canonical());
            assert_eq!(unproven.instance_of(ty, &hierarchy), None);
            assert_eq!(real.same_object(unproven), None);
            assert_eq!(unproven.same_object(&real), None);
        }
        let read = member(
            "net/minecraft/core/Registry",
            "getKey",
            "(Ljava/lang/Object;)Lnet/minecraft/resources/Identifier;",
        );
        assert!(matches!(
            host.invoke_instance(&read, &registry, &[Value::Host(forged)]),
            Err(NativeError::UnknownHostCall(_))
        ));
        assert_eq!(host.unknown_host_call_count(), 5);
    }
}

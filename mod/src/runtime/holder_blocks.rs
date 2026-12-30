//! What a block registered through 26.3 `Registry.registerForHolder` declares.
//!
//! `registerForHolder` makes the same `WritableRegistry.register(key, value, BUILT_IN)` call as
//! `register` and differs only in what it returns. Puzzles Lib's `registerBlock` uses it, so each
//! of Stoneworks' 607 blocks reached the host by this road alone and stayed without a declaration.
//! This path shares the normal registration checks for plain blocks, slabs, stairs,
//! walls, rotated pillars and verified block entities. Subclasses and unverified
//! settings never imply a template.
//!
//! A plain block still gets no declaration, and one count that says why, when:
//!
//! * a setting the declaration carries is unknown (`undeclarable_builder_record`);
//! * its states are not known to be the single state of a `Block`;
//! * its collision, speed, jump or random ticks are unknown or not a plain block's. No
//!   declaration carries them, and none of them has an omission count of its own.
//!
//! What its declaration cannot carry (map color, sounds, instrument) is counted by
//! `declare_registration`, once per setting and block.
use crate::runtime::builder_settings::{BuilderSettings, facet};
use crate::runtime::hotspot_api::blocks::{slabs, stairs, walls};
use crate::runtime::{BLOCK_CLASS, RegistryDeclaration, StdHost, Value, expect_ref, jar_object};

const BLOCK: &str = "minecraft:block";

/// The plain block may have other states than `Block`'s own one.
pub(crate) const STATES: &str = "net/minecraft/core/Registry#register minecraft:block: the plain block's states are not known to be the vanilla one";
/// The plain block may not collide, or not move or tick, as the declared one will.
pub(crate) const BEHAVIOUR: &str = "net/minecraft/core/Registry#register minecraft:block: the declaration cannot carry the requested collision, speed, jump or random ticks";

/// Whether the block collides, moves an entity and ticks as `BlockBehaviour$Properties.of()` has
/// it: `hasCollision`, no random ticks and both factors `1.0F`.
pub(crate) fn plain_behaviour(row: &BuilderSettings) -> bool {
    !row.unknown(facet::COLLISION | facet::SPEED_FACTOR | facet::JUMP_FACTOR | facet::RANDOM_TICKS)
        && !row.contains_key("noCollision")
        && !row.contains_key("randomTicks")
        && ["speedFactor", "jumpFactor"]
            .iter()
            .all(|factor| row.get(factor).is_none_or(|value| value == "1"))
}

impl StdHost {
    /// The declaration of `block`, which `registerForHolder` registered as `id` (module docs).
    /// The caller records the row.
    pub(crate) fn declare_holder_block(
        &mut self,
        id: &str,
        block: &Value,
    ) -> Option<RegistryDeclaration> {
        if !self.is_entity_block(block)
            && !self.is_retained_pillar(block)
            // `declare_registration` asks these three for their own proof.
            && !matches!(
                jar_object::object_class(block),
                Some(slabs::CLASS | stairs::CLASS | walls::CLASS)
            )
        {
            // An object, never text that spells its key.
            if jar_object::object_class(block) != Some(BLOCK_CLASS) {
                return None;
            }
            // An explicit adapter's row stays opaque and counts nothing.
            if !self
                .declared_registrations
                .contains(&format!("{BLOCK}/{id}"))
                && let Some(omission) = self.plain_block_omission(block)
            {
                self.count_declaration_omission(omission);
                return None;
            }
        }
        self.declare_registration(BLOCK, id, block)
    }

    /// Why the plain `block` may not be declared. `None` too for one with no settings (its
    /// constructor was counted) or with unknown ones: `declare_registration` leaves both out and
    /// counts the second.
    fn plain_block_omission(&self, block: &Value) -> Option<&'static str> {
        let marker = expect_ref(block)?;
        let row = self.block_property_builders.get(marker)?;
        if self.undeclarable_builder_record(BLOCK, block).is_some() {
            return None;
        }
        // `Block.createBlockStateDefinition` is a lone `return`: any property is someone's edit.
        if self.linked_classes.contains_key(BLOCK_CLASS)
            || self.unknown_block_state_definitions.contains(marker)
            || self
                .block_state_properties
                .get(marker)
                .is_some_and(|properties| !properties.is_empty())
            || self
                .block_default_states
                .get(marker)
                .is_some_and(|values| !values.is_empty())
        {
            return Some(STATES);
        }
        (!plain_behaviour(row)).then_some(BEHAVIOUR)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::block_item_links::{BLOCK_PROPERTY, UNDECLARED_BLOCK};
    use crate::runtime::{
        BLOCK_PROPERTIES_CLASS, BLOCK_PROPERTIES_DESC, Host, HostKind, HostRef, MethodRef,
        NativeJar, RegistryEntry, StatePropertyInfo, host_ids, host_registry,
    };
    use std::collections::BTreeMap;

    const HOLDER: &str = "Lnet/minecraft/core/Holder$Reference;";
    const UNKNOWN: &str = "net/minecraft/core/Registry#register minecraft:block: BlockBehaviour$Properties settings the declaration carries are not known";

    type Chain<'a> = &'a [(&'a str, &'a str, Vec<Value>)];

    fn call(owner: &str, name: &str, descriptor: &str) -> MethodRef {
        MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        }
    }

    fn vanilla(id: &str) -> Value {
        crate::runtime::game_object::server_value(format!("game/block/minecraft:{id}"))
    }

    /// `new class(properties.setId(demo:id)...)`, `properties` being `ofFullCopy(source)` or
    /// `of()`. A jar's class reaches `Block.<init>` as its super call.
    fn build(
        host: &mut StdHost,
        class: &str,
        id: &str,
        source: Option<&Value>,
        chain: Chain<'_>,
    ) -> Value {
        const COPIED: &str = "Lnet/minecraft/world/level/block/state/BlockBehaviour;";
        let (factory, params, args) = match source {
            Some(source) => ("ofFullCopy", COPIED, std::slice::from_ref(source)),
            None => ("of", "", &[][..]),
        };
        let setter = |name: &str, params: &str| {
            call(
                BLOCK_PROPERTIES_CLASS,
                name,
                &format!("({params}){BLOCK_PROPERTIES_DESC}"),
            )
        };
        let builder = host.invoke(&setter(factory, params), args).unwrap();
        let key = host_ids::resource_key_named(BLOCK, &format!("demo:{id}"));
        host.invoke_instance(
            &setter("setId", "Lnet/minecraft/resources/ResourceKey;"),
            &builder,
            &[key],
        )
        .unwrap();
        for (name, params, args) in chain {
            host.invoke_instance(&setter(name, params), &builder, args)
                .unwrap();
        }
        let block = Value::Host(HostRef::new(HostKind::JarObject, format!("{class}#07")));
        host.invoke_instance(
            &call(
                BLOCK_CLASS,
                "<init>",
                &format!("({BLOCK_PROPERTIES_DESC})V"),
            ),
            &block,
            std::slice::from_ref(&builder),
        )
        .unwrap();
        block
    }

    fn register(host: &mut StdHost, name: &str, result: &str, id: &str, block: &Value) {
        let method = call(
            "net/minecraft/core/Registry",
            name,
            &format!(
                "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/ResourceKey;Ljava/lang/Object;){result}"
            ),
        );
        let key = host_ids::resource_key_named(BLOCK, &format!("demo:{id}"));
        host.invoke(
            &method,
            &[host_registry::registry(BLOCK), key, block.clone()],
        )
        .unwrap();
    }

    fn for_holder(host: &mut StdHost, block: &Value) -> Option<RegistryDeclaration> {
        register(host, "registerForHolder", HOLDER, "plain", block);
        let row = host.registrations.last().unwrap();
        assert_eq!(
            (row.registry.as_str(), row.id.as_str()),
            (BLOCK, "demo:plain")
        );
        row.declaration.clone()
    }

    fn counts(host: &StdHost) -> BTreeMap<String, usize> {
        host.unknown_host_calls().into_iter().collect()
    }

    /// Stoneworks: `new Block(ofFullCopy(base).setId(key))`, then `registerForHolder`. The row is
    /// `register`'s, and so is every count.
    #[test]
    fn a_plain_block_registered_for_its_holder_is_declared_as_register_declares_it() {
        for (source, hardness, resistance, omitted) in [
            ("stone", "1.5", "6", &["map color", "instrument"][..]),
            ("sandstone", "0.8", "0.8", &["map color", "instrument"]),
            (
                "basalt",
                "1.25",
                "4.2",
                &["map color", "sounds", "instrument"],
            ),
        ] {
            let source = vanilla(source);
            let mut host = StdHost::new();
            let block = build(&mut host, BLOCK_CLASS, "plain", Some(&source), &[]);
            assert_eq!(host.unknown_host_call_count(), 0);
            let declared = for_holder(&mut host, &block);
            let Some(RegistryDeclaration::Block { properties, .. }) = &declared else {
                panic!("{source:?}: {declared:?}");
            };
            let expected = [
                ("explosion_resistance", resistance),
                ("friction", "0.6"),
                ("hardness", hardness),
                ("requires_tool", "true"),
            ]
            .map(|(name, value)| (name.to_owned(), value.to_owned()));
            assert_eq!(*properties, BTreeMap::from(expected), "{source:?}");
            assert_eq!(
                counts(&host),
                omitted
                    .iter()
                    .map(|setting| (
                        format!("net/minecraft/core/Registry#register minecraft:block: the declaration cannot carry the requested {setting}"),
                        1
                    ))
                    .collect::<BTreeMap<_, _>>(),
                "{source:?}"
            );
            assert_eq!(host.declaration_omission_count(), omitted.len() as u64);

            let mut direct = StdHost::new();
            let block = build(&mut direct, BLOCK_CLASS, "plain", Some(&source), &[]);
            register(
                &mut direct,
                "register",
                "Ljava/lang/Object;",
                "plain",
                &block,
            );
            assert_eq!(direct.registrations[0].declaration, declared);
            assert_eq!(counts(&direct), counts(&host));
        }
    }

    #[test]
    fn unknown_settings_are_counted_and_declare_nothing() {
        let cobblestone = vanilla("cobblestone");
        let unknown_setter: Chain<'_> = &[("setFlammable", "", vec![])];
        for (source, chain) in [(Some(&cobblestone), &[][..]), (None, unknown_setter)] {
            let mut host = StdHost::new();
            let block = build(&mut host, BLOCK_CLASS, "plain", source, chain);
            let before = host.unknown_host_calls();
            assert!(!before.iter().any(|(call, _)| call == UNKNOWN));
            assert_eq!(for_holder(&mut host, &block), None, "{source:?}");
            assert_eq!(counts(&host)[UNKNOWN], 1, "{source:?}");
            assert_eq!(host.declaration_omission_count(), 1, "{source:?}");
        }
    }

    /// A jar's subclass has methods of its own, and a text spelling a block's key is no block.
    #[test]
    fn nothing_but_an_object_of_block_itself_is_declared() {
        let mut host = StdHost::new();
        let own = build(&mut host, "demo/OwnBlock", "plain", None, &[]);
        assert!(
            host.block_property_builders
                .contains_key(expect_ref(&own).unwrap())
        );
        assert_eq!(for_holder(&mut host, &own), None);
        let block = build(&mut host, BLOCK_CLASS, "plain", None, &[]);
        let text = Value::Ref(expect_ref(&block).cloned());
        assert_eq!(host.declare_holder_block("demo:plain", &text), None);
        assert_eq!(host.unknown_host_call_count(), 0);
        // The id is taken: `MappedRegistry.register` throws.
        let mut host = StdHost::new();
        let block = build(&mut host, BLOCK_CLASS, "plain", None, &[]);
        assert!(for_holder(&mut host, &block).is_some());
    }

    #[test]
    fn a_state_edit_is_counted_and_declares_nothing() {
        let marker = format!("{BLOCK_CLASS}#07");
        let edits: [&dyn Fn(&mut StdHost); 3] = [
            &|host| {
                host.unknown_block_state_definitions.insert(marker.clone());
            },
            &|host| {
                let lit = StatePropertyInfo {
                    field: "LIT".into(),
                    kind: "boolean".into(),
                    values: vec!["true".into(), "false".into()],
                };
                host.block_state_properties
                    .insert(marker.clone(), BTreeMap::from([("lit".into(), lit)]));
            },
            &|host| {
                host.block_default_states.insert(
                    marker.clone(),
                    BTreeMap::from([("lit".into(), "false".into())]),
                );
            },
        ];
        for (index, edit) in edits.iter().enumerate() {
            let mut host = StdHost::new();
            let block = build(&mut host, BLOCK_CLASS, "plain", None, &[]);
            edit(&mut host);
            assert_eq!(for_holder(&mut host, &block), None, "{index}");
            assert_eq!(
                counts(&host),
                BTreeMap::from([(STATES.to_owned(), 1)]),
                "{index}"
            );
        }
        // The empty definition a plain block commits is no edit.
        let mut host = StdHost::new();
        let block = build(&mut host, BLOCK_CLASS, "plain", None, &[]);
        host.block_state_properties
            .insert(marker.clone(), BTreeMap::new());
        assert!(for_holder(&mut host, &block).is_some());
        assert_eq!(host.unknown_host_call_count(), 0);
    }

    #[test]
    fn uncarried_behaviour_is_counted_and_declares_nothing() {
        let chains: [Chain<'_>; 4] = [
            &[("noCollision", "", vec![])],
            &[("randomTicks", "", vec![])],
            &[("speedFactor", "F", vec![Value::Float(0.4)])],
            &[("jumpFactor", "F", vec![Value::Float(0.5)])],
        ];
        for chain in chains {
            let mut host = StdHost::new();
            let block = build(&mut host, BLOCK_CLASS, "plain", None, chain);
            assert_eq!(for_holder(&mut host, &block), None, "{chain:?}");
            assert_eq!(
                counts(&host),
                BTreeMap::from([(BEHAVIOUR.to_owned(), 1)]),
                "{chain:?}"
            );
        }
        // An uncaptured source's collision stays unknown when every declared value is rewritten.
        let mut host = StdHost::new();
        let rewritten: Chain<'_> = &[
            ("noOcclusion", "", vec![]),
            ("strength", "F", vec![Value::Float(1.0)]),
            ("friction", "F", vec![Value::Float(0.6)]),
            ("requiresCorrectToolForDrops", "", vec![]),
        ];
        let source = vanilla("cobblestone");
        let block = build(&mut host, BLOCK_CLASS, "plain", Some(&source), rewritten);
        assert_eq!(for_holder(&mut host, &block), None);
        assert_eq!(counts(&host), BTreeMap::from([(BEHAVIOUR.to_owned(), 1)]));
        // The default, written out, is still the default.
        let mut host = StdHost::new();
        let same: Chain<'_> = &[("speedFactor", "F", vec![Value::Float(1.0)])];
        let block = build(&mut host, BLOCK_CLASS, "plain", None, same);
        assert!(for_holder(&mut host, &block).is_some());
    }

    /// An adapter's row is the metadata's to describe: opaque here, with nothing counted.
    #[test]
    fn an_explicit_adapter_keeps_its_row() {
        let mut host = StdHost::new();
        host.declared_registrations
            .insert(format!("{BLOCK}/demo:plain"));
        let chain: Chain<'_> = &[("noCollision", "", vec![])];
        let block = build(&mut host, BLOCK_CLASS, "plain", None, chain);
        assert_eq!(for_holder(&mut host, &block), None);
        assert_eq!(host.unknown_host_call_count(), 0);
    }

    /// A `BlockItem` names, and so places, only the block that was declared.
    #[test]
    fn a_block_item_places_a_declared_plain_block_only() {
        for (chain, placed) in [(&[][..], true), (&[("noCollision", "", vec![])][..], false)] {
            let mut host = StdHost::new();
            let block = build(&mut host, BLOCK_CLASS, "plain", None, chain);
            assert_eq!(for_holder(&mut host, &block).is_some(), placed);
            let item = "net/minecraft/world/item/BlockItem#09";
            host.note_block_item(item, &block);
            host.inferred_declarations
                .insert("minecraft:item/demo:plain".into());
            host.registrations.push(RegistryEntry {
                registry: "minecraft:item".into(),
                id: "demo:plain".into(),
                value: Value::Host(HostRef::new(HostKind::JarObject, item)),
                declaration: Some(RegistryDeclaration::Item {
                    template: "minecraft:brick".into(),
                    properties: BTreeMap::new(),
                }),
            });
            NativeJar::default().link_block_items(&mut host);
            let Some(RegistryDeclaration::Item { properties, .. }) =
                &host.registrations[1].declaration
            else {
                panic!("item declaration")
            };
            assert_eq!(
                properties.get(BLOCK_PROPERTY).map(String::as_str),
                placed.then_some("demo:plain")
            );
            assert_eq!(counts(&host).contains_key(UNDECLARED_BLOCK), !placed);
        }
    }
}

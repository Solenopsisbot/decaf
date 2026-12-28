//! What a mod block built through 26.3 `BaseEntityBlock(Properties)` declares.
//!
//! The constructor (javap) is `super(properties)` and nothing else (0..5), and the class overrides
//! none of the methods that read a copied setting. So such a block has its builder's settings, the
//! states its own class defines and the default its own constructor registers, exactly as a direct
//! `Block` subclass has.
//!
//! The constructor stays counted by its ordinary route: nothing here answers it. Once its state
//! definition is proved, [`HostContext::retain_entity_block`] keeps the builder's settings on the
//! block, which is what lets its registration declare it.
//!
//! The declaration has no block entity, menu, ticker or use of the block, and its template is
//! plain stone. Nothing may place that as if it were the mod's block, so the declaration brings no
//! item, and a `BlockItem` built with the block does not name it
//! ([`crate::runtime::block_item_links::ENTITY_BLOCK`], counted once per item).
use super::*;
use crate::runtime::mixin_handlers::Role;

const BEHAVIOUR: &str = "net/minecraft/world/level/block/state/BlockBehaviour";

/// What reads a copied setting the declaration carries (26.3 `Block`, `BlockBehaviour`). An
/// override answers something else than the builder's.
const GETTERS: [(&str, &str); 3] = [
    ("defaultDestroyTime", "()F"),
    ("getExplosionResistance", "()F"),
    ("getFriction", "()F"),
];

/// The settings no declaration can be made without knowing.
const NEEDED: u32 = facet::DESTROY_TIME
    | facet::EXPLOSION_RESISTANCE
    | facet::FRICTION
    | facet::REQUIRES_TOOL
    | facet::OCCLUSION
    | facet::COLLISION;

impl StdHost {
    /// Whether `block` is a mod's block whose vanilla base is BaseEntityBlock, with its state
    /// definition committed.
    pub(crate) fn is_entity_block(&self, block: &Value) -> bool {
        expect_ref(block)
            .and_then(|marker| self.jvm_block_owners.get(marker))
            .is_some_and(|owner| owner.vanilla_base == ENTITY_BASE)
    }

    /// Whether a block built through `base(Properties)` keeps and reads the settings of the
    /// builder it was handed: no jar replaces the three classes, and no selected Mixin on them
    /// runs in the constructors, makes a copied field storable or may replace one of [`GETTERS`].
    /// `base` is a direct `Block` subclass that overrides none of these.
    pub(super) fn builder_settings_kept(&self, base: &str) -> bool {
        self.subclass_settings_kept(base, PROPS_CTOR)
    }

    /// [`Self::builder_settings_kept`] for a block built through `base(descriptor)`. `StairBlock`
    /// does override one of [`GETTERS`]: what that answers is `stairs.rs`'s question.
    pub(super) fn subclass_settings_kept(&self, base: &str, descriptor: &str) -> bool {
        self.subclass_settings_kept_except(base, descriptor, &|_| false)
    }

    /// [`Self::subclass_settings_kept`], where the caller has read the Mixins on `base` that
    /// `proven` names and found none to run in its constructor or to reach a builder.
    pub(super) fn subclass_settings_kept_except(
        &self,
        base: &str,
        descriptor: &str,
        proven: &dyn Fn(&str) -> bool,
    ) -> bool {
        let classes = [base, BLOCK_CLASS, BEHAVIOUR];
        !self.is_neoforge_game_classes()
            && classes
                .iter()
                .all(|class| !self.linked_classes.contains_key(class))
            && self.block_subclass_keeps_builder(base, descriptor, proven)
            && [
                ("explosionResistance", "F"),
                ("friction", "F"),
                ("hasCollision", "Z"),
            ]
            .iter()
            .all(|(name, desc)| self.game_final_field_kept(BEHAVIOUR, name, desc))
            && match self.game_mixins() {
                crate::runtime::GameMixins::Absent => true,
                crate::runtime::GameMixins::Pending => false,
                crate::runtime::GameMixins::Selected(selection) => classes.iter().all(|class| {
                    selection
                        .on(class)
                        .iter()
                        .flat_map(|m| &m.summary.members)
                        .filter(|member| {
                            matches!(
                                member.role,
                                Role::Injector(_) | Role::Overwrite | Role::Merged
                            )
                        })
                        .all(|member| {
                            !member
                                .selectors
                                .iter()
                                .any(|sel| GETTERS.iter().any(|(name, _)| sel.may_select(name)))
                        })
                }),
            }
    }
}

impl HostContext<'_, '_> {
    /// Keep the builder's settings on a mod block built through `BaseEntityBlock(Properties)`,
    /// once [`BlockDeclaration::finish`] has recorded its states. `true` when they were kept.
    ///
    /// Nothing is answered or uncounted: the constructor has been counted by its own route.
    pub fn retain_entity_block(&mut self, ctor: &MethodRef, block: &Value, args: &[Value]) -> bool {
        let Value::Host(handle) = block else {
            return false;
        };
        let (Some(marker), Some((class, _))) =
            (java_block(handle), jar_object::parse_key(handle.key()))
        else {
            return false;
        };
        if ctor.owner != ENTITY_BASE
            || ctor.descriptor != PROPS_CTOR
            || !declaration_constructor(ctor, args)
            || !self.inherits_block_settings(class)
            || !self.runtime.host.builder_settings_kept(ENTITY_BASE)
        {
            return false;
        }
        let host = &mut self.runtime.host;
        if !host.is_entity_block(block)
            || !host.block_state_properties.contains_key(marker)
            || host.unknown_block_state_definitions.contains(marker)
        {
            return false;
        }
        // No declaration says that a block has no collision.
        let Some(settings) = args
            .first()
            .and_then(expect_ref)
            .and_then(|builder| host.block_property_builders.get(builder))
            .filter(|row| {
                row.id().is_some() && !row.unknown(NEEDED) && !row.contains_key("noCollision")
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
        host.block_property_builders
            .insert(marker.to_owned(), settings);
        true
    }

    /// Whether every class from the mod's `class` up to BaseEntityBlock was read and leaves
    /// [`GETTERS`] alone.
    fn inherits_block_settings(&self, class: &str) -> bool {
        let mut class = class;
        for _ in 0..32 {
            if class == ENTITY_BASE {
                return true;
            }
            let Some(file) = self.runtime.linked.get(class) else {
                return false;
            };
            if file.methods.iter().any(|method| {
                GETTERS
                    .iter()
                    .any(|(name, desc)| method.name == *name && method.descriptor == *desc)
            }) {
                return false;
            }
            class = &file.super_name;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::GameMixins;
    use crate::runtime::block_gameplay::beside_defaults;
    use crate::runtime::block_item_links::{BLOCK_PROPERTY, ENTITY_BLOCK};

    const BUILDER: &str = "block/properties/3";
    const POST: &str = "demo/Post#07";

    fn member(owner: &str, name: &str, descriptor: &str) -> MethodRef {
        MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        }
    }

    fn ctor() -> MethodRef {
        member(ENTITY_BASE, "<init>", PROPS_CTOR)
    }

    fn args() -> [Value; 1] {
        [Value::Ref(Some(BUILDER.into()))]
    }

    fn object(key: &str) -> Value {
        Value::Host(HostRef::new(HostKind::JarObject, key))
    }

    fn waterlogged() -> Value {
        Value::Host(HostRef::new(HostKind::BlockStateProperty, "WATERLOGGED"))
    }

    /// Trading Post 26.3.0's `TradingPostBlock` as far as its settings and states go (javap): a
    /// BaseEntityBlock with its own `WATERLOGGED` and one `add` of it. `None` without a JDK.
    fn session() -> Option<HostSession> {
        let classes = crate::runtime::mixin_handlers::testing::javac(
            "entity-blocks",
            &[
                (
                    "net/minecraft/world/level/block/state/properties/Property.java",
                    "package net.minecraft.world.level.block.state.properties; public class Property {}",
                ),
                (
                    "net/minecraft/world/level/block/state/properties/BooleanProperty.java",
                    "package net.minecraft.world.level.block.state.properties; public class BooleanProperty extends Property {}",
                ),
                (
                    "net/minecraft/world/level/block/state/StateDefinition.java",
                    "package net.minecraft.world.level.block.state; import net.minecraft.world.level.block.state.properties.Property;\n\
                     public class StateDefinition { public static class Builder { public Builder add(Property... p) { return this; } } }",
                ),
                (
                    "net/minecraft/world/level/block/BaseEntityBlock.java",
                    "package net.minecraft.world.level.block; import net.minecraft.world.level.block.state.StateDefinition;\n\
                     public abstract class BaseEntityBlock {\n\
                       protected void createBlockStateDefinition(StateDefinition.Builder b) {}\n\
                       public float getFriction() { return 0; } }",
                ),
                (
                    "demo/Post.java",
                    "package demo; import net.minecraft.world.level.block.state.StateDefinition;\n\
                     import net.minecraft.world.level.block.state.properties.BooleanProperty;\n\
                     public class Post extends net.minecraft.world.level.block.BaseEntityBlock {\n\
                       public static final BooleanProperty WATERLOGGED = null;\n\
                       protected void createBlockStateDefinition(StateDefinition.Builder b) { b.add(WATERLOGGED); } }",
                ),
                (
                    "demo/Low.java",
                    "package demo; public class Low extends Post {}",
                ),
                (
                    "demo/Slick.java",
                    "package demo; public class Slick extends Post { public float getFriction() { return 1; } }",
                ),
            ],
        )?;
        let mut host = StdHost::new();
        host.link_classes(
            "fixture",
            classes
                .iter()
                .filter(|(name, _)| name.starts_with("demo/"))
                .map(|(_, bytes)| ClassFile::parse(bytes).unwrap()),
        )
        .unwrap();
        let mut row = BuilderSettings::default();
        row.set_id(Some(crate::runtime::host_ids::resource_key_named(
            "minecraft:block",
            "demo:post",
        )));
        // `strength(2.5F)`.
        for setting in ["destroyTime", "explosionResistance"] {
            assert!(row.insert(setting.into(), "2.5".to_owned()));
        }
        host.block_property_builders
            .insert(BUILDER.into(), row.into());
        Some(HostSession::new(
            NativeJar::default(),
            host,
            std::sync::Arc::new(Routes::default()),
        ))
    }

    /// Commit the state definition of `key`, as the bridge has before it retains the block.
    fn define(ctx: &mut HostContext<'_, '_>, key: &str) {
        let plan = ctx
            .block_declaration(BlockHooks::default(), &ctor(), &object(key), &args())
            .unwrap();
        assert_eq!(plan.fields().len(), 1);
        assert!(plan.finish(ctx.runtime.host, &[waterlogged()]));
    }

    /// `registerDefaultState(stateDefinition.any().setValue(WATERLOGGED, false))`.
    fn register_dry(host: &mut StdHost, key: &str) {
        let block = &Value::Host(host.jvm_block_owners[key].block.clone());
        let mut call = |r: MethodRef, receiver: &Value, args: &[Value]| {
            host.jvm_block_call(&r, receiver, args).unwrap().unwrap()
        };
        let definition = call(
            member(BLOCK_CLASS, "stateDefinition", &format!("L{DEFINITION};")),
            block,
            &[],
        );
        let any = call(member(DEFINITION, "any", ANY), &definition, &[]);
        let dry = [waterlogged(), Value::Boxed(Boxed::Boolean(false))];
        let state = call(member(STATE, "setValue", SET), &any, &dry);
        let write = member(
            BLOCK_CLASS,
            "registerDefaultState",
            &format!("({STATE_DESC})V"),
        );
        assert_eq!(call(write, block, &[state]), Value::Void);
    }

    fn declaration(host: &StdHost, key: &str) -> Option<RegistryDeclaration> {
        host.inferred_declaration("minecraft:block", &object(key))
    }

    #[test]
    fn an_entity_block_declares_its_builder_and_states_and_no_item() {
        let Some(mut session) = session() else {
            return;
        };
        for key in [POST, "demo/Low#08"] {
            let mut ctx = session.enter();
            let block = object(key);
            // The constructor's own answer is a count, and keeps nothing.
            let before = ctx.host().unknown_host_call_count();
            Host::invoke_instance(ctx.runtime.host, &ctor(), &block, &args()).unwrap();
            assert_eq!(ctx.host().unknown_host_call_count(), before + 1);
            assert!(!ctx.retain_entity_block(&ctor(), &block, &args()));
            define(&mut ctx, key);
            assert!(declaration(ctx.host(), key).is_none());

            assert!(ctx.retain_entity_block(&ctor(), &block, &args()));
            assert!(!ctx.retain_entity_block(&ctor(), &block, &args()));
            register_dry(ctx.runtime.host, key);
            assert_eq!(ctx.host().unknown_host_call_count(), before + 1);
            // A later write to the builder is not the block's.
            let live = builder_row_mut(&mut ctx.runtime.host.block_property_builders, BUILDER);
            assert!(live.unwrap().insert("destroyTime".into(), "9.0".to_owned()));
            assert_eq!(
                declaration(ctx.host(), key),
                Some(RegistryDeclaration::Block {
                    template: INFERRED_BLOCK_TEMPLATE.to_owned(),
                    properties: beside_defaults([
                        ("default_state:waterlogged", "false"),
                        ("explosion_resistance", "2.5"),
                        ("friction", "0.6"),
                        ("hardness", "2.5"),
                        ("occludes", "true"),
                        ("requires_tool", "false"),
                        ("state_property:waterlogged", "boolean|true,false"),
                    ]),
                    item: false,
                })
            );
            let live = builder_row_mut(&mut ctx.runtime.host.block_property_builders, BUILDER);
            assert!(live.unwrap().insert("destroyTime".into(), "2.5".to_owned()));
        }
    }

    /// The `BlockItem` stays an item that places nothing, and that is counted.
    #[test]
    fn an_entity_blocks_item_never_places_the_plain_block() {
        let Some(mut session) = session() else {
            return;
        };
        let mut ctx = session.enter();
        let block = object(POST);
        define(&mut ctx, POST);
        assert!(ctx.retain_entity_block(&ctor(), &block, &args()));
        let host = &mut ctx.runtime.host;
        let item = "net/minecraft/world/item/BlockItem#09";
        host.note_block_item(item, &block);
        // Puzzles Lib registers both objects through registerForHolder.
        // Exercise its block declaration path before linking the block item.
        register_dry(host, POST);
        host.record_observed_registry("minecraft:block", "demo:post".into(), block);
        assert_eq!(host.registrations[0].declaration, declaration(host, POST));
        assert!(host.registrations[0].declaration.is_some());
        assert!(
            host.inferred_declarations
                .contains("minecraft:block/demo:post")
        );
        host.inferred_declarations
            .insert("minecraft:item/demo:post".into());
        host.registrations.push(RegistryEntry {
            registry: "minecraft:item".into(),
            id: "demo:post".into(),
            value: object(item),
            declaration: Some(RegistryDeclaration::Item {
                template: INFERRED_ITEM_TEMPLATE.to_owned(),
                properties: BTreeMap::new(),
            }),
        });
        NativeJar::default().link_block_items(host);
        assert_eq!(host.unknown_host_calls(), [(ENTITY_BLOCK.to_owned(), 1)]);
        let Some(RegistryDeclaration::Item { properties, .. }) = &host.registrations[1].declaration
        else {
            panic!("item declaration")
        };
        assert!(!properties.contains_key(BLOCK_PROPERTY));
        let content = crate::runtime::content::declarations(host.registrations());
        let crate::runtime::content::ContentDeclaration::Block(block) = &content[0] else {
            panic!("block declaration")
        };
        assert!(!block.item && block.block_item.is_none());
    }

    #[test]
    fn an_unproved_entity_block_keeps_nothing() {
        let kept = |key: &str, change: &dyn Fn(&mut StdHost), owner: &str| {
            let mut session = session()?;
            let mut ctx = session.enter();
            define(&mut ctx, key);
            change(ctx.runtime.host);
            let ctor = member(owner, "<init>", PROPS_CTOR);
            let kept = ctx.retain_entity_block(&ctor, &object(key), &args());
            assert_eq!(declaration(ctx.host(), key).is_some(), kept);
            Some(kept)
        };
        let Some(plain) = kept(POST, &|_| {}, ENTITY_BASE) else {
            return;
        };
        assert!(plain);
        // Its own friction, and another vanilla constructor.
        assert_eq!(kept("demo/Slick#07", &|_| {}, ENTITY_BASE), Some(false));
        assert_eq!(kept(POST, &|_| {}, BLOCK_CLASS), Some(false));
        let edit = |host: &mut StdHost, edit: &dyn Fn(&mut BuilderSettings)| {
            edit(builder_row_mut(&mut host.block_property_builders, BUILDER).unwrap());
        };
        let changes: [&dyn Fn(&mut StdHost); 9] = [
            &|host| host.install_game_mixins(GameMixins::Pending),
            &|host| host.neoforge_game_classes = Some(true),
            &|host| {
                host.block_property_builders.remove(BUILDER);
            },
            &|host| {
                host.block_state_properties.remove(POST);
            },
            &|host| {
                host.unknown_block_state_definitions.insert(POST.into());
            },
            &|host| edit(host, &|row| row.set_id(None)),
            &|host| edit(host, &|row| row.mark_unknown(facet::FRICTION)),
            &|host| edit(host, &|row| row.mark_unknown(facet::COLLISION)),
            &|host| {
                edit(host, &|row| {
                    assert!(row.insert("noCollision".into(), "true".into()));
                });
            },
        ];
        for (index, change) in changes.iter().enumerate() {
            assert_eq!(kept(POST, change, ENTITY_BASE), Some(false), "{index}");
        }
    }
}

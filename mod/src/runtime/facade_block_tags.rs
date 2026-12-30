//! Whether the block being broken is in a block tag (`BlockState.is(TagKey)`) while Fabric's
//! `PlayerBlockBreakEvents.BEFORE` listeners run.
//!
//! Lootr's `HandleBreak.beforeBlockBreak` asks its state argument
//! `is(#lootr:prevent_break)`, then `is(#lootr:enable_break)`, on every break. A false first
//! answer allows the break at once.
//!
//! **What 26.3 does** (javap -c -p of the 26.3 game jar): `is(TagKey)` is `TypedInstance`'s
//! default method, `typeHolder().is(tag)`. `BlockStateBase.typeHolder` is
//! `getBlock().builtInRegistryHolder()`, and `Holder$Reference.is` looks the key up in its `tags`,
//! which each data load binds anew.
//!
//! **What the façade does:**
//!
//! - **The read is counted.** The game server's tags are not the ones Fabric binds: its `c:` tags
//!   are NeoForge's, mods' additions to vanilla tags and Fabric's tag aliases are not in them, and
//!   code that changes how tags load is not run there. So the game reads none of them, and the
//!   façade answers only a firing whose tags are proven to be Fabric's
//!   ([`crate::runtime::events::EventContext::tags_proven`]), which no embedder can show yet.
//! - **The fact** of such a firing is [`crate::runtime::events::EventContext::break_block_tags`]: every
//!   block tag bound as this break starts, each with whether it holds the block. It is read for
//!   each break and kept for none, so a reload is seen at the next one.
//! - **A tag that is not listed refuses** (counted). Vanilla would answer false, but a tag missing
//!   from the fact is no proof that the block is outside it. A tag that is bound and empty answers
//!   false.
//! - **The receiver** is the state this firing hands its listeners. Every other state refuses, and
//!   so does this one in any other event, outside a firing, and after a call that may have changed
//!   the world or its data and had no answer ([`StdHost::note_unanswered_world_call`]).
//! - **Mixins.** None may touch the methods above or `bindTags`, or store one of the three fields.
//!   World Weaver's `HolderReferenceAccessor` has a setter for `tags`, and is known by its class
//!   file: an interface of two accessors with no code of its own. Its one caller,
//!   `BiomeTagModificationWorker`, sets the tags of biome holders only.

use crate::runtime::events::GameEvent;
use crate::runtime::{MethodRef, StdHost, Value};

const STATE: &str = "net/minecraft/world/level/block/state/BlockState";
const BASE: &str = "net/minecraft/world/level/block/state/BlockBehaviour$BlockStateBase";
const STATE_HOLDER: &str = "net/minecraft/world/level/block/state/StateHolder";
const TYPED: &str = "net/minecraft/core/TypedInstance";
const BLOCK: &str = "net/minecraft/world/level/block/Block";
const REFERENCE: &str = "net/minecraft/core/Holder$Reference";

const IN_TAG: (&str, &str) = ("is", "(Lnet/minecraft/tags/TagKey;)Z");
const TYPE_HOLDER: (&str, &str) = ("typeHolder", "()Lnet/minecraft/core/Holder;");
const GET_BLOCK: (&str, &str) = ("getBlock", "()Lnet/minecraft/world/level/block/Block;");

/// What `state.is(tag)` runs, and what binds the tags it reads.
const READS: &[(&str, (&str, &str))] = &[
    (STATE, IN_TAG),
    (BASE, IN_TAG),
    (STATE_HOLDER, IN_TAG),
    (TYPED, IN_TAG),
    (STATE, TYPE_HOLDER),
    (BASE, TYPE_HOLDER),
    (STATE_HOLDER, TYPE_HOLDER),
    (STATE, GET_BLOCK),
    (BASE, GET_BLOCK),
    (STATE_HOLDER, GET_BLOCK),
    (
        BLOCK,
        (
            "builtInRegistryHolder",
            "()Lnet/minecraft/core/Holder$Reference;",
        ),
    ),
];

const HOLDER_READS: &[(&str, (&str, &str))] = &[
    (REFERENCE, IN_TAG),
    (REFERENCE, ("boundTags", "()Ljava/util/Set;")),
    (REFERENCE, ("bindTags", "(Ljava/util/Collection;)V")),
];

/// The fields those methods read.
const FIELDS: &[(&str, &str, &str)] = &[
    (STATE_HOLDER, "owner", "Ljava/lang/Object;"),
    (
        BLOCK,
        "builtInRegistryHolder",
        "Lnet/minecraft/core/Holder$Reference;",
    ),
];

/// World Weaver 26.302.2's accessor (javap), by the SHA-256 of its class.
const WOVER: &str = "de/ambertation/wover/biome/mixin/HolderReferenceAccessor";
const WOVER_DIGEST: [u8; 32] = [
    0xd1, 0xe8, 0xbb, 0xc9, 0xa1, 0xf1, 0x7d, 0xcb, 0xc8, 0xa4, 0xfc, 0xef, 0x9d, 0x14, 0x80, 0x60,
    0xb4, 0x87, 0x4a, 0x53, 0x7d, 0x8a, 0xc1, 0x01, 0x61, 0xb2, 0xce, 0x37, 0xdf, 0xf6, 0xf6, 0xeb,
];

/// Whether `r` is `is(TagKey)`, through any class a block state's call can name.
pub(crate) fn is_read(r: &MethodRef) -> bool {
    (r.name.as_str(), r.descriptor.as_str()) == IN_TAG
        && [STATE, BASE, TYPED].contains(&r.owner.as_str())
}

impl StdHost {
    /// Both nonempty item stacks and block states ask the registry holder about a tag.
    pub(crate) fn holder_tag_reads_kept(&self) -> bool {
        // Reference.tags is not final. A plain shadow can be assigned by any
        // injected or merged method, even when it has no setter accessor.
        HOLDER_READS.iter().all(|(owner, (name, descriptor))| {
            self.game_method_untouched(owner, name, descriptor, &|_| false)
        }) && self.game_field_never_stored_beside(REFERENCE, "tags", "Ljava/util/Set;", &|mixin| {
            mixin == WOVER && self.launch_mixin_is(WOVER, &WOVER_DIGEST)
        })
    }

    /// Whether no Mixin of the launch may change what a block state says of its tags.
    fn block_tag_reads_kept(&self) -> bool {
        READS.iter().all(|(owner, (name, descriptor))| {
            self.game_method_untouched(owner, name, descriptor, &|_| false)
        }) && self.holder_tag_reads_kept()
            && FIELDS.iter().all(|(owner, name, descriptor)| {
                self.game_field_untouched(owner, name, descriptor)
                    && self.game_initializers_leave(owner, name, descriptor)
            })
    }

    /// The answer to a call [`is_read`] accepts on `receiver`, or `None` when it must refuse
    /// (module docs).
    pub(crate) fn broken_block_in_tag(
        &self,
        receiver: &Value,
        r: &MethodRef,
        args: &[Value],
    ) -> Option<Value> {
        let [tag] = args else {
            return None;
        };
        if !is_read(r) || self.failed_server_attempt() {
            return None;
        }
        let firing = self.game_event.as_deref()?;
        if firing.event != GameEvent::BlockBreakBefore || !firing.hands_out_state(receiver) {
            return None;
        }
        let (registry, tag) = crate::runtime::recipe_models::tag_key_parts(tag)?;
        if registry != "minecraft:block" || !firing.context.tags_proven {
            return None;
        }
        let held = *firing.context.break_block_tags.as_ref()?.get(&tag)?;
        self.block_tag_reads_kept()
            .then(|| Value::Int(i32::from(held)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::events::{ClickedState, EventContext, EventFiring, GameListener, ListenerCall};
    use crate::runtime::hotspot_api::blocks::selected::{LaunchClasses, MixinInterfaces};
    use crate::runtime::mixin_handlers::testing::javac;
    use crate::runtime::{ClassFile, GameMixins, Host, NativeError, Selection};
    use std::collections::BTreeMap;
    use std::sync::Arc;

    const PREVENT: &str = "lootr:prevent_break";
    const ENABLE: &str = "lootr:enable_break";
    const LOG: &str = "minecraft:oak_log[axis=y]";
    const CHEST: &str = "lootr:lootr_chest[facing=north]";

    fn method(owner: &str, (name, descriptor): (&str, &str)) -> MethodRef {
        MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        }
    }

    /// `TagKey.create(<registry>, <id>)`, as Lootr's `LootrTags$Blocks` makes its own.
    fn tag_in(registry: &str, id: &str) -> Value {
        crate::runtime::host_ids::tag_key(
            &crate::runtime::host_ids::registry_key_of(registry),
            &crate::runtime::host_ids::identifier_of_text(id),
            Some(id.to_owned()),
        )
    }

    fn tag(id: &str) -> Value {
        tag_in("minecraft:block", id)
    }

    /// `event` about a block in the state `text`, under a server that binds `tags`.
    fn firing(event: GameEvent, text: &str, tags: Option<&[(&str, bool)]>) -> EventFiring {
        let state = ClickedState::parse(text).unwrap();
        let context = EventContext {
            pos: Some([1, 64, -3]),
            block: Some(state.block.clone()),
            break_snapshot: Some(state),
            // As an embedder that had proven them would say, so that what else refuses is seen.
            tags_proven: true,
            break_block_tags: tags.map(|tags| {
                Arc::new(
                    tags.iter()
                        .map(|(tag, held)| ((*tag).to_owned(), *held))
                        .collect(),
                )
            }),
            ..EventContext::default()
        };
        EventFiring::new(event, Default::default(), context)
    }

    fn breaking(text: &str, tags: &[(&str, bool)]) -> EventFiring {
        firing(GameEvent::BlockBreakBefore, text, Some(tags))
    }

    fn listener(event: GameEvent) -> GameListener {
        GameListener::fabric_in_jvm(event, Value::Int(0)).unwrap()
    }

    /// Start a listener for `firing`: its call, and the `BlockState` it was handed.
    fn enter(host: &mut StdHost, firing: &mut EventFiring) -> (ListenerCall, Value) {
        let entered = listener(firing.event).enter(firing, host).unwrap();
        let call = entered.unwrap();
        let state = call.arguments[3].clone();
        (call, state)
    }

    /// A counted unknown must raise here, even when its result is primitive.
    fn strict() -> StdHost {
        StdHost::new().with_strict_unknown_host_calls()
    }

    /// The answer, or `None` for a refusal, which names the call.
    fn ask_as(host: &mut StdHost, owner: &str, state: &Value, tag: Value) -> Option<bool> {
        let r = method(owner, IN_TAG);
        match host.invoke_instance(&r, state, &[tag]) {
            Ok(Value::Int(answer @ (0 | 1))) => Some(answer == 1),
            Err(NativeError::UnknownHostCall(refused)) => {
                assert_eq!(refused, r);
                None
            }
            other => panic!("{other:?}"),
        }
    }

    fn ask(host: &mut StdHost, state: &Value, id: &str) -> Option<bool> {
        ask_as(host, STATE, state, tag(id))
    }

    /// A vanilla state known whole, a block's only state, and a mod's block known by its id.
    #[test]
    fn the_broken_blocks_live_tags_answer() {
        for text in [LOG, "minecraft:iron_block", CHEST] {
            for (prevent, enable) in [(false, false), (true, false), (true, true)] {
                let mut host = strict();
                let mut broken = breaking(text, &[(PREVENT, prevent), (ENABLE, enable)]);
                let (_, state) = enter(&mut host, &mut broken);
                for owner in [STATE, BASE, TYPED] {
                    let answer = ask_as(&mut host, owner, &state, tag(PREVENT));
                    assert_eq!(answer, Some(prevent), "{text} {owner}");
                    let answer = ask_as(&mut host, owner, &state, tag(ENABLE));
                    assert_eq!(answer, Some(enable), "{text} {owner}");
                }
                assert_eq!(host.unknown_host_call_count(), 0);
            }
        }
        assert!(!is_read(&method("demo/State", IN_TAG)));
        assert!(!is_read(&method(STATE, ("is", "(Ljava/lang/Object;)Z"))));
    }

    /// The facts a game server's own tags give, which are not Fabric's: nothing is answered,
    /// neither a member nor an outsider, through any class of the call.
    #[test]
    fn tags_not_proven_fabrics_are_counted() {
        for held in [false, true] {
            let mut host = strict();
            let mut broken = breaking(LOG, &[(PREVENT, held)]);
            broken.context.tags_proven = false;
            let (_, state) = enter(&mut host, &mut broken);
            for owner in [STATE, BASE, TYPED] {
                assert_eq!(ask_as(&mut host, owner, &state, tag(PREVENT)), None);
            }
        }
    }

    #[test]
    fn a_tag_the_server_does_not_bind_is_not_an_empty_one() {
        let asked = |tags: Option<&[(&str, bool)]>, asked: Value| {
            let mut host = strict();
            let mut broken = firing(GameEvent::BlockBreakBefore, CHEST, tags);
            let (_, state) = enter(&mut host, &mut broken);
            ask_as(&mut host, STATE, &state, asked)
        };
        let bound: &[(&str, bool)] = &[(ENABLE, false), ("minecraft:axes", true)];
        assert_eq!(asked(Some(bound), tag(ENABLE)), Some(false));
        assert_eq!(asked(Some(bound), tag(PREVENT)), None);
        assert_eq!(asked(Some(&[]), tag(PREVENT)), None);
        // Nothing was read.
        assert_eq!(asked(None, tag(PREVENT)), None);
        // Another registry's tag of a bound name, and what is no known key.
        let item = tag_in("minecraft:item", "minecraft:axes");
        assert_eq!(asked(Some(bound), item), None);
        assert_eq!(asked(Some(bound), Value::Ref(None)), None);
        assert_eq!(asked(Some(bound), Value::Ref(Some(ENABLE.into()))), None);
    }

    /// The state of a vanilla block is one object across breaks, so a listener may keep it over a
    /// `/reload`: it answers from the running break or not at all.
    #[test]
    fn a_kept_state_reads_the_running_break() {
        let mut host = strict();
        let mut first = breaking(LOG, &[(PREVENT, false)]);
        let (call, state) = enter(&mut host, &mut first);
        assert_eq!(ask(&mut host, &state, PREVENT), Some(false));
        listener(first.event).leave(call, &mut first, &mut host);
        assert_eq!(ask(&mut host, &state, PREVENT), None, "after the break");

        let mut reloaded = breaking(LOG, &[(PREVENT, true)]);
        let (call, again) = enter(&mut host, &mut reloaded);
        assert_eq!(again, state);
        assert_eq!(ask(&mut host, &state, PREVENT), Some(true));
        listener(reloaded.event).leave(call, &mut reloaded, &mut host);

        // The reload dropped the tag.
        let mut dropped = breaking(LOG, &[]);
        let (call, _) = enter(&mut host, &mut dropped);
        assert_eq!(ask(&mut host, &state, PREVENT), None);
        listener(dropped.event).leave(call, &mut dropped, &mut host);

        // Another block's break says nothing of this one.
        let mut other = breaking("minecraft:birch_log[axis=y]", &[(PREVENT, true)]);
        let (_, birch) = enter(&mut host, &mut other);
        assert_eq!(ask(&mut host, &state, PREVENT), None);
        assert_eq!(ask(&mut host, &birch, PREVENT), Some(true));
    }

    #[test]
    fn only_a_break_about_to_happen_answers() {
        for event in [GameEvent::BlockBreakAfter, GameEvent::BlockBreakCanceled] {
            let mut host = strict();
            let mut other = firing(event, LOG, Some(&[(PREVENT, true)]));
            let (_, state) = enter(&mut host, &mut other);
            assert_eq!(ask(&mut host, &state, PREVENT), None, "{event:?}");
        }
    }

    #[test]
    fn an_unanswered_world_call_ends_that_listeners_reads() {
        let set = method(
            "net/minecraft/world/level/Level",
            (
                "setBlock",
                "(Lnet/minecraft/core/BlockPos;Lnet/minecraft/world/level/block/state/BlockState;I)Z",
            ),
        );
        let mut host = strict();
        let mut broken = breaking(LOG, &[(PREVENT, false)]);
        let (call, state) = enter(&mut host, &mut broken);
        assert_eq!(ask(&mut host, &state, PREVENT), Some(false));
        host.note_unanswered_world_call(&set, None, &[]);
        assert_eq!(ask(&mut host, &state, PREVENT), None);
        listener(broken.event).leave(call, &mut broken, &mut host);
        // The live world never got the call, so the next listener reads it as it is.
        let (_, state) = enter(&mut host, &mut broken);
        assert_eq!(ask(&mut host, &state, PREVENT), Some(false));
        host.note_refused_call();
        assert_eq!(ask(&mut host, &state, PREVENT), None);
    }

    fn answers(mixins: GameMixins) -> bool {
        let mut host = strict();
        host.install_game_mixins(mixins);
        let mut broken = breaking(LOG, &[(PREVENT, true)]);
        let (_, state) = enter(&mut host, &mut broken);
        ask(&mut host, &state, PREVENT) == Some(true)
    }

    /// Whether the read answers under a launch whose one Mixin is `name`, on `target`.
    /// `None` without a javac.
    fn under(name: &str, digest: [u8; 32], target: &str, kind: &str, body: &str) -> Option<bool> {
        let (package, simple) = name.rsplit_once('/').unwrap();
        let source = format!(
            "package {}; import org.spongepowered.asm.mixin.*;\n\
             import org.spongepowered.asm.mixin.gen.*;\n\
             import org.spongepowered.asm.mixin.injection.*;\n\
             import org.spongepowered.asm.mixin.injection.callback.*;\n\
             @Mixin(targets = \"{}\")\n\
             public {kind} {simple} {{ {body} }}",
            package.replace('/', "."),
            target.replace('/', ".")
        );
        let path = format!("{name}.java");
        let compiled = javac("block-tags", &[(path.as_str(), source.as_str())])?;
        let classes: BTreeMap<String, ClassFile> = compiled
            .into_iter()
            .map(|(name, bytes)| (name, ClassFile::parse(&bytes).unwrap()))
            .collect();
        let rows = [(name.to_owned(), [target.to_owned()].into())].into();
        let mut selection = Selection::build(&rows, vec![], &|name| classes.get(name));
        let mut launch = LaunchClasses::default();
        let edges = MixinInterfaces {
            is_interface: kind == "interface",
            accessor: kind == "interface",
            declared: vec![],
            soft: vec![],
        };
        launch.mixins.insert(name.to_owned(), (digest, edges));
        selection.launch_classes = Some(launch);
        Some(answers(GameMixins::Selected(selection.into())))
    }

    #[test]
    fn a_mixin_on_the_way_refuses() {
        let on = |target: &str, method: &str| {
            let body = format!(
                "@Inject(method = \"{method}\", at = @At(\"HEAD\")) private void h(CallbackInfo ci) {{}}"
            );
            under("demo/Hook", [1; 32], target, "class", &body)
        };
        let Some(answer) = on(STATE, "getSoundType") else {
            return;
        };
        assert!(answer, "a handler elsewhere on the state");
        assert_eq!(on(TYPED, "is(Ljava/lang/Object;)Z"), Some(true));
        for (target, (name, descriptor)) in READS.iter().chain(HOLDER_READS) {
            let whole = format!("{name}{descriptor}");
            assert_eq!(on(target, &whole), Some(false), "{target} {whole}");
        }
    }

    #[test]
    fn a_mixin_that_may_store_a_field_refuses() {
        const SETTER: &str = "@Accessor(\"tags\") java.util.Set<?> wover_getTags(); \
             @Accessor(\"tags\") void wover_setTags(java.util.Set<?> tags);";
        const GETTER: &str = "@Accessor(\"tags\") java.util.Set<?> wover_getTags();";
        let Some(reviewed) = under(WOVER, WOVER_DIGEST, REFERENCE, "interface", SETTER) else {
            return;
        };
        assert!(reviewed, "World Weaver's own accessor");
        for (name, digest, body, expected) in [
            // Another file under the name, and the reviewed file's digest under another name.
            (WOVER, [0; 32], SETTER, false),
            ("demo/Setter", WOVER_DIGEST, SETTER, false),
            ("demo/Getter", [1; 32], GETTER, true),
        ] {
            let answer = under(name, digest, REFERENCE, "interface", body);
            assert_eq!(answer, Some(expected), "{name}");
        }
        for (target, body) in [
            (
                STATE_HOLDER,
                "@Shadow @Final @Mutable protected Object owner;",
            ),
            (REFERENCE, "@Shadow @Mutable private java.util.Set<?> tags;"),
        ] {
            let answer = under("demo/Swap", [1; 32], target, "abstract class", body);
            assert_eq!(answer, Some(false), "{target}");
        }
        for body in [
            "@Shadow private java.util.Set<?> tags; public void replace() { tags = null; }",
            "@Shadow private java.util.Set<?> tags; \
             @Inject(method = \"bindValue\", at = @At(\"HEAD\")) \
             private void h(CallbackInfo ci) { tags = null; }",
        ] {
            let answer = under("demo/Store", [1; 32], REFERENCE, "abstract class", body);
            assert_eq!(answer, Some(false), "{body}");
        }
        let read_only =
            "@Shadow private java.util.Set<?> tags; public Object look() { return tags; }";
        assert_eq!(
            under(
                "demo/Reader",
                [1; 32],
                REFERENCE,
                "abstract class",
                read_only
            ),
            Some(true)
        );
        let kept = "@Shadow @Final protected Object owner;";
        let answer = under("demo/Look", [1; 32], STATE_HOLDER, "abstract class", kept);
        assert_eq!(answer, Some(true));
    }

    #[test]
    fn an_unread_mixin_on_any_class_of_the_read_refuses() {
        assert!(answers(GameMixins::Absent));
        // Before the launch's selection is read.
        assert!(!answers(GameMixins::Pending));
        for target in [STATE, BASE, STATE_HOLDER, TYPED, BLOCK, REFERENCE] {
            let rows = [("demo/Unread".to_owned(), [target.to_owned()].into())].into();
            let selection = Selection::build(&rows, vec![], &|_| None);
            assert!(!answers(GameMixins::Selected(selection.into())), "{target}");
        }
    }
}

//! Scoreboard tags of the player breaking a block (`Entity.entityTags()`) while Fabric's
//! `PlayerBlockBreakEvents.BEFORE` listeners run.
//!
//! FallingTree asks `player.entityTags().contains("fallingtree-disabled")` on every break, and
//! again for each configured tag.
//!
//! **What 26.3 does** (javap -c -p of the 26.3 game jar): `Entity` alone declares `entityTags()`,
//! as `return this.tags`, a `HashSet` its constructor makes. `addTag` and `removeTag` write that
//! set, and so does anyone who holds it. No class down to `ServerPlayer` overrides the three.
//!
//! **What the façade does:**
//!
//! - **The fact** is [`crate::runtime::events::EventContext::break_tags`], which the game reads for the
//!   breaking player's current body as the firing starts (`mod/src/server_facts.rs`, from
//!   Sunrise's `EntityRef::tags`). An empty set is one that was read. `None` refuses.
//! - **One set per body.** The answer is a view (`server_views.rs`), the same object at each call
//!   on one `ServerPlayer`. A view kept from an earlier break reads the running break's tags, as
//!   the entity's own set would.
//! - **What it answers.** `contains` of a string or `null`, `size` and `isEmpty`. The order of a
//!   `HashSet` depends on every tag it ever held, so iteration, streams, copies and text refuse.
//!   So does each write: the live entity would not get it.
//! - **When it refuses** (counted): another player, an old life, another login, any other event, a
//!   call outside a firing, and a set the running listener may have changed without the game
//!   seeing it ([`StdHost::note_unanswered_world_call`]).
//! - **Mixins.** Decaf weaves none into a game class, so none may touch the three methods or
//!   replace the field. ServerCore's handler on `addTag` was read whole, and is known by its
//!   class file: it runs at `HEAD`, cannot cancel, and only sets a flag of its own.

use crate::runtime::events::GameEvent;
use crate::runtime::facade_stance::RECEIVERS;
use crate::runtime::game_object::handle_key;
use crate::runtime::{MethodRef, NativeError, StdHost, Value};
use std::collections::BTreeSet;

const ENTITY: &str = "net/minecraft/world/entity/Entity";
const SET: &str = "Ljava/util/Set;";
const READ: (&str, &str) = ("entityTags", "()Ljava/util/Set;");
const ADD: (&str, &str) = ("addTag", "(Ljava/lang/String;)Z");
const REMOVE: (&str, &str) = ("removeTag", "(Ljava/lang/String;)Z");

/// `servercore$onTagAdded` of ServerCore 1.5.21+26.3 (javap), by the SHA-256 of its class.
const SERVERCORE: &str = "me/wesley1808/servercore/mixin/features/activation_range/EntityMixin";
const SERVERCORE_DIGEST: [u8; 32] = [
    0x5b, 0x6f, 0x53, 0xdb, 0x1b, 0x52, 0x94, 0xe0, 0x22, 0xee, 0xc3, 0x02, 0x95, 0x58, 0xc5, 0xdf,
    0x85, 0x8d, 0xf0, 0x37, 0x28, 0x1c, 0xb1, 0xe0, 0x02, 0x35, 0xae, 0x69, 0xcb, 0x2b, 0xdc, 0x79,
];

/// Whether `r` is `entityTags()`, through any class a server player's handle can name.
pub(crate) fn is_read(r: &MethodRef) -> bool {
    (r.name.as_str(), r.descriptor.as_str()) == READ && RECEIVERS.contains(&r.owner.as_str())
}

impl StdHost {
    /// Whether no Mixin of the launch may change which tags the entity's set holds.
    fn break_tags_kept(&self) -> bool {
        RECEIVERS.iter().all(|owner| {
            [READ, ADD, REMOVE].iter().all(|(name, descriptor)| {
                self.game_method_untouched(owner, name, descriptor, &|mixin| {
                    *name == ADD.0
                        && mixin == SERVERCORE
                        && self.launch_mixin_is(SERVERCORE, &SERVERCORE_DIGEST)
                })
            })
        }) && self.game_field_untouched(ENTITY, "tags", SET)
            && self.game_initializers_leave(ENTITY, "tags", SET)
    }

    /// The tags of the player object `key` names, while the running firing is their break and
    /// they are as the game read them (module docs).
    fn break_tags_of(&self, key: &str) -> Option<&BTreeSet<String>> {
        if self.failed_server_attempt() || !self.players_settled() {
            return None;
        }
        let firing = self.game_event.as_deref()?;
        if firing.event != GameEvent::BlockBreakBefore {
            return None;
        }
        let uuid = firing.context.player?;
        let player = firing.facade.players.iter().find(|p| p.uuid == uuid)?;
        let current = crate::runtime::game_object::listed_player(player);
        if player.session == 0 || handle_key(&current) != Some(key) {
            return None;
        }
        let tags = firing.context.break_tags.as_ref()?;
        self.break_tags_kept().then_some(tags)
    }

    /// The answer to a call [`is_read`] accepts on the player object `receiver`, or `None` when
    /// it must refuse (module docs).
    pub(crate) fn breaking_player_tags(
        &mut self,
        receiver: &Value,
        r: &MethodRef,
        args: &[Value],
    ) -> Option<Value> {
        if !is_read(r) || !args.is_empty() || self.unavailable_server_read(receiver, r) {
            return None;
        }
        let key = handle_key(receiver)?;
        self.break_tags_of(key)?;
        Some(self.tags_view(key))
    }

    /// A call on a set [`Self::breaking_player_tags`] gave. A refused one may have been a write,
    /// so it ends the running listener's reads of the players.
    pub(crate) fn entity_tags_call(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        args: &[Value],
    ) -> Result<Value, NativeError> {
        if let Some(answer) = self.entity_tags_read(r, receiver, args) {
            return Ok(answer);
        }
        self.note_unanswered_world_call(r, Some(receiver), args);
        Err(NativeError::UnknownHostCall(r.clone()))
    }

    fn entity_tags_read(&self, r: &MethodRef, receiver: &Value, args: &[Value]) -> Option<Value> {
        if !matches!(r.owner.as_str(), "java/util/Set" | "java/util/Collection") {
            return None;
        }
        let tags = self.break_tags_of(self.tags_view_owner(receiver)?)?;
        match (r.name.as_str(), r.descriptor.as_str(), args) {
            ("contains", "(Ljava/lang/Object;)Z", [Value::Ref(tag)]) => {
                let held = tag.as_ref().is_some_and(|tag| tags.contains(tag.as_str()));
                Some(Value::Int(i32::from(held)))
            }
            ("size", "()I", []) => Some(Value::Int(tags.len().try_into().ok()?)),
            ("isEmpty", "()Z", []) => Some(Value::Int(i32::from(tags.is_empty()))),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::events::{EventContext, EventFacade, EventFiring, FacadePlayer, GameListener};
    use crate::runtime::hotspot_api::blocks::selected::{LaunchClasses, MixinInterfaces};
    use crate::runtime::mixin_handlers::testing::javac;
    use crate::runtime::{ClassFile, GameMixins, Host, HostKind, HostRef, Selection};
    use std::collections::BTreeMap;

    const ALEX: u128 = 0x0123_4567_89ab_cdef_0011_2233_4455_6677;
    const SAM: u128 = 42;
    const PLAYER: &str = "net/minecraft/world/entity/player/Player";
    const OFF: &str = "fallingtree-disabled";
    const CONTAINS: (&str, &str) = ("contains", "(Ljava/lang/Object;)Z");

    fn method(owner: &str, (name, descriptor): (&str, &str)) -> MethodRef {
        MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        }
    }

    fn player(uuid: u128, life: &str) -> Value {
        Value::Host(HostRef::new(
            HostKind::GameEntity,
            format!("game/player/{uuid:032x}/{life}/7"),
        ))
    }

    fn text(tag: &str) -> Value {
        Value::Ref(Some(tag.to_owned()))
    }

    /// `event` about Alex (session 2, `life`), with Sam (session 1, life 0) online too.
    fn firing(event: GameEvent, life: u32, tags: Option<&[&str]>) -> EventFiring {
        let listed = |uuid, session, life| FacadePlayer {
            uuid,
            name: "Player".into(),
            level: Some("minecraft:overworld".into()),
            entity_id: Some(7),
            session,
            life,
        };
        let facade = EventFacade {
            players: vec![listed(ALEX, 2, life), listed(SAM, 1, 0)],
            ..EventFacade::default()
        };
        let break_tags = tags.map(|tags| tags.iter().map(ToString::to_string).collect());
        let context = EventContext {
            level: Some("minecraft:overworld".into()),
            player: Some(ALEX),
            pos: Some([1, 64, -3]),
            block: Some("minecraft:stone".into()),
            break_tags,
            ..EventContext::default()
        };
        EventFiring::new(event, facade.into(), context)
    }

    fn breaking(tags: Option<&[&str]>) -> EventFiring {
        firing(GameEvent::BlockBreakBefore, 1, tags)
    }

    fn host_with(firing: EventFiring) -> StdHost {
        let mut host = StdHost::new();
        host.set_game_event_firing(Some(firing));
        host
    }

    /// The answer, or `None` for a refusal, which names the call.
    fn ask(host: &mut StdHost, r: &MethodRef, receiver: &Value, args: &[Value]) -> Option<Value> {
        match host.invoke_instance(r, receiver, args) {
            Ok(answer) => Some(answer),
            Err(NativeError::UnknownHostCall(refused)) => {
                assert_eq!(&refused, r);
                None
            }
            other => panic!("{other:?}"),
        }
    }

    fn tags(host: &mut StdHost, target: &Value) -> Option<Value> {
        ask(host, &method(PLAYER, READ), target, &[])
    }

    fn contains(host: &mut StdHost, set: &Value, tag: Value) -> Option<bool> {
        match ask(host, &method("java/util/Set", CONTAINS), set, &[tag])? {
            Value::Int(answer @ (0 | 1)) => Some(answer == 1),
            other => panic!("{other:?}"),
        }
    }

    fn number(host: &mut StdHost, set: &Value, call: (&str, &str)) -> Option<Value> {
        ask(host, &method("java/util/Set", call), set, &[])
    }

    #[test]
    fn the_breaking_players_live_tags_answer() {
        let cases: [(&[&str], bool, i32); 3] = [
            (&[], false, 0),
            (&[OFF], true, 1),
            (&["other", "caf\u{e9}"], false, 2),
        ];
        for (given, off, size) in cases {
            for owner in RECEIVERS {
                let mut host = host_with(breaking(Some(given)));
                let alex = player(ALEX, "2.1");
                let set = ask(&mut host, &method(owner, READ), &alex, &[]).unwrap();
                assert_eq!(contains(&mut host, &set, text(OFF)), Some(off));
                assert_eq!(contains(&mut host, &set, Value::Ref(None)), Some(false));
                for tag in given {
                    assert_eq!(contains(&mut host, &set, text(tag)), Some(true));
                }
                let count = number(&mut host, &set, ("size", "()I"));
                assert_eq!(count, Some(Value::Int(size)));
                let empty = number(&mut host, &set, ("isEmpty", "()Z"));
                assert_eq!(empty, Some(Value::Int(i32::from(size == 0))));
                assert_eq!(host.unknown_host_call_count(), 0);
            }
        }
        assert!(!is_read(&method("demo/Player", READ)));
        let other = ("entityTags", "(I)Ljava/util/Set;");
        assert!(!is_read(&method(PLAYER, other)));
        assert!(!is_read(&method(PLAYER, ADD)));
    }

    #[test]
    fn tags_the_game_did_not_give_are_never_empty() {
        let mut host = host_with(breaking(None));
        assert_eq!(tags(&mut host, &player(ALEX, "2.1")), None);
        // Sam breaks nothing. Then Alex's old life, another login's, one to come and no login.
        for target in [
            player(SAM, "1.0"),
            player(ALEX, "2.0"),
            player(ALEX, "1.1"),
            player(ALEX, "2.2"),
            player(ALEX, "0.0"),
        ] {
            let mut host = host_with(breaking(Some(&[])));
            assert_eq!(tags(&mut host, &target), None, "{target:?}");
        }
        for event in [
            GameEvent::BlockBreakAfter,
            GameEvent::BlockBreakCanceled,
            GameEvent::AttackBlock,
        ] {
            let mut host = host_with(firing(event, 1, Some(&[])));
            let r = method(PLAYER, READ);
            let answer = host.invoke_instance(&r, &player(ALEX, "2.1"), &[]);
            assert!(
                !matches!(&answer, Ok(set) if crate::runtime::server_views::entity_tags(set)),
                "{event:?}: {answer:?}"
            );
        }
    }

    /// `ServerPlayer.tags` is one object, so a listener that keeps it sees the next break's tags,
    /// and a respawn's body has a set of its own.
    #[test]
    fn a_kept_set_is_the_bodys_own() {
        let mut host = host_with(breaking(Some(&[])));
        let alex = player(ALEX, "2.1");
        let set = tags(&mut host, &alex).unwrap();
        assert_eq!(tags(&mut host, &alex).as_ref(), Some(&set));
        assert_eq!(contains(&mut host, &set, text(OFF)), Some(false));

        host.set_game_event_firing(Some(breaking(Some(&[OFF]))));
        assert_eq!(tags(&mut host, &alex).as_ref(), Some(&set));
        assert_eq!(contains(&mut host, &set, text(OFF)), Some(true));

        host.set_game_event_firing(Some(breaking(None)));
        assert_eq!(contains(&mut host, &set, text(OFF)), None);
        host.set_game_event_firing(None);
        assert_eq!(contains(&mut host, &set, text(OFF)), None);

        let respawned = firing(GameEvent::BlockBreakBefore, 2, Some(&[]));
        host.set_game_event_firing(Some(respawned));
        let next = tags(&mut host, &player(ALEX, "2.2")).unwrap();
        assert_ne!(next, set);
        assert_eq!(contains(&mut host, &next, text(OFF)), Some(false));
        assert_eq!(contains(&mut host, &set, text(OFF)), None);

        // The next server's player is another object under the same key.
        host.start_server_views();
        host.set_game_event_firing(Some(breaking(Some(&[]))));
        assert_eq!(contains(&mut host, &set, text(OFF)), None);
        assert_ne!(tags(&mut host, &alex), Some(set));
    }

    /// Order, copies and writes refuse, and what they may have changed is not read again.
    #[test]
    fn what_the_set_cannot_prove_refuses_and_ends_the_reads() {
        for (name, descriptor, args) in [
            ("add", "(Ljava/lang/Object;)Z", vec![text(OFF)]),
            ("remove", "(Ljava/lang/Object;)Z", vec![text(OFF)]),
            ("clear", "()V", vec![]),
            ("iterator", "()Ljava/util/Iterator;", vec![]),
            ("stream", "()Ljava/util/stream/Stream;", vec![]),
            ("toArray", "()[Ljava/lang/Object;", vec![]),
            // A mod's own object may equal a string.
            ("contains", CONTAINS.1, vec![player(ALEX, "2.1")]),
        ] {
            let mut host = host_with(breaking(Some(&["other"])));
            let alex = player(ALEX, "2.1");
            let set = tags(&mut host, &alex).unwrap();
            assert_eq!(contains(&mut host, &set, text(OFF)), Some(false));
            let r = method("java/util/Set", (name, descriptor));
            assert_eq!(ask(&mut host, &r, &set, &args), None, "{name}");
            assert_eq!(contains(&mut host, &set, text(OFF)), None, "{name}");
            assert_eq!(tags(&mut host, &alex), None, "{name}");
        }
    }

    /// Two sets with equal tags are equal in Java, which no comparison of handles can say.
    #[test]
    fn another_set_does_not_answer_equality_with_it() {
        let mut host = host_with(breaking(Some(&[])));
        let set = tags(&mut host, &player(ALEX, "2.1")).unwrap();
        let empty =
            host.factory_unmodifiable("java/util/Collections", "unmodifiableSet", "set", vec![]);
        let equals = method("java/util/Set", ("equals", "(Ljava/lang/Object;)Z"));
        let before = host.unknown_host_call_count();
        let _ = host.invoke_instance(&equals, &empty, &[set]);
        assert_eq!(host.unknown_host_call_count(), before + 1);
    }

    #[test]
    fn an_unanswered_tag_write_ends_that_listeners_reads() {
        let handler = crate::runtime::game_object::server_value("game/server".into());
        let listener = GameListener::fabric_in_jvm(GameEvent::BlockBreakBefore, handler).unwrap();
        let mut host = StdHost::with_counted_history();
        let alex = player(ALEX, "2.1");
        let mut firing = breaking(Some(&[]));
        assert!(host_with(firing.clone()).holds_clicked_state());
        for write in [ADD, REMOVE] {
            let call = listener.enter(&mut firing, &mut host).unwrap().unwrap();
            let set = tags(&mut host, &alex).unwrap();
            let health = method(PLAYER, ("getHealth", "()F"));
            host.note_unanswered_world_call(&health, None, &[]);
            assert_eq!(contains(&mut host, &set, text(OFF)), Some(false));
            host.note_unanswered_world_call(&method(ENTITY, write), None, &[]);
            assert_eq!(contains(&mut host, &set, text(OFF)), None, "{write:?}");
            assert_eq!(tags(&mut host, &alex), None, "{write:?}");
            listener.leave(call, &mut firing, &mut host);
            assert_eq!(contains(&mut host, &set, text(OFF)), None);
        }
    }

    /// Alex's tags under a launch whose one Mixin on `Entity` is `source`, named `name`.
    fn under(name: &str, digest: [u8; 32], body: &str) -> Option<Option<bool>> {
        let (package, simple) = name.rsplit_once('/').unwrap();
        let source = format!(
            "package {}; import org.spongepowered.asm.mixin.*;\n\
             import org.spongepowered.asm.mixin.injection.*;\n\
             import org.spongepowered.asm.mixin.injection.callback.*;\n\
             @Mixin(targets = \"net.minecraft.world.entity.Entity\")\n\
             public abstract class {simple} {{ {body} }}",
            package.replace('/', ".")
        );
        let path = format!("{name}.java");
        let compiled = javac("break-tags", &[(path.as_str(), source.as_str())])?;
        let classes: BTreeMap<String, ClassFile> = compiled
            .into_iter()
            .map(|(name, bytes)| (name, ClassFile::parse(&bytes).unwrap()))
            .collect();
        let rows = [(name.to_owned(), [ENTITY.to_owned()].into())].into();
        let mut selection =
            Selection::build(&rows, vec![], &|name| classes.get(name)).with_empty_field_stores();
        let mut launch = LaunchClasses::default();
        let edges = MixinInterfaces {
            is_interface: false,
            accessor: false,
            declared: vec![],
            soft: vec![],
        };
        launch.mixins.insert(name.to_owned(), (digest, edges));
        selection.launch_classes = Some(launch);
        let mut host = host_with(breaking(Some(&[])));
        host.install_game_mixins(GameMixins::Selected(selection.into()));
        let set = tags(&mut host, &player(ALEX, "2.1"));
        Some(set.and_then(|set| contains(&mut host, &set, text(OFF))))
    }

    fn handler(method: &str) -> String {
        format!(
            "@Inject(method = \"{method}\", at = @At(\"HEAD\"))\n\
             private void hook(CallbackInfo ci) {{}}"
        )
    }

    #[test]
    fn only_the_reviewed_handler_may_stand_on_the_path() {
        let Some(answer) = under(SERVERCORE, SERVERCORE_DIGEST, &handler("addTag")) else {
            return;
        };
        assert_eq!(answer, Some(false));
        for (name, digest, method, expected) in [
            // Another file under the name, and the reviewed file's digest under another name.
            (SERVERCORE, [0; 32], "addTag", None),
            ("demo/Unread", SERVERCORE_DIGEST, "addTag", None),
            // The review covers `addTag` alone.
            (SERVERCORE, SERVERCORE_DIGEST, "entityTags", None),
            (SERVERCORE, SERVERCORE_DIGEST, "removeTag", None),
            // A handler elsewhere on the entity changes no tag.
            ("demo/Unread", [1; 32], "getEncodeId", Some(false)),
        ] {
            let answer = under(name, digest, &handler(method)).unwrap();
            assert_eq!(answer, expected, "{name} {method}");
        }
    }

    #[test]
    fn a_mixin_that_may_replace_the_set_refuses_it() {
        let shadow = "@Shadow @Final @Mutable private java.util.Set<String> tags;";
        let Some(answer) = under("demo/Swap", [1; 32], shadow) else {
            return;
        };
        assert_eq!(answer, None);
        let kept = "@Shadow @Final private java.util.Set<String> tags;";
        assert_eq!(under("demo/Look", [1; 32], kept), Some(Some(false)));
    }

    #[test]
    fn an_unread_mixin_on_any_class_of_the_player_refuses() {
        let answers = |mixins: GameMixins| {
            let mut host = host_with(breaking(Some(&[])));
            host.install_game_mixins(mixins);
            tags(&mut host, &player(ALEX, "2.1")).is_some()
        };
        assert!(answers(GameMixins::Absent));
        // Before the launch's selection is read.
        assert!(!answers(GameMixins::Pending));
        for target in RECEIVERS {
            let rows = [("demo/Unread".to_owned(), [target.to_owned()].into())].into();
            let selection = Selection::build(&rows, vec![], &|_| None);
            assert!(!answers(GameMixins::Selected(selection.into())), "{target}");
        }
    }
}

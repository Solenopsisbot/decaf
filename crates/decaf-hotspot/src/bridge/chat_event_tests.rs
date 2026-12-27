//! The click-to-copy members `chat_events` answers: which ones, on which surface, and under which
//! Mixins. `bench.rs` (`click_to_copy_text`) runs them on HotSpot behind the pinned shims.

use super::chat_events::{COPY_KEY, FastChat, READS, SHOW_KEY, is_chat_event};
use super::{Facts, Fail, Fast, State, fast_routes};
use crate::facts::Shim;
use horizon_native_java::{GameMixins, Host, HostKind, HostRef, MethodRef, StdHost, Value};

const MUTABLE: &str = "net/minecraft/network/chat/MutableComponent";
const COPY: &str = "net/minecraft/network/chat/ClickEvent$CopyToClipboard";
const SHOW: &str = "net/minecraft/network/chat/HoverEvent$ShowText";
const PINNED: &str = "c7d02f8d9c00c8cf17c54e7efd5bc67dc18f331bb140c76a0ae6fe20b8ec44cd";

/// The members of the three classes, answered or not, in the order of their routes.
const MEMBERS: [(&str, &str, &str, Option<FastChat>); 15] = [
    (
        MUTABLE,
        "withStyle",
        "(Ljava/util/function/UnaryOperator;)Lnet/minecraft/network/chat/MutableComponent;",
        Some(FastChat::WithStyle),
    ),
    (
        MUTABLE,
        "withStyle",
        "(Lnet/minecraft/network/chat/Style;)Lnet/minecraft/network/chat/MutableComponent;",
        None,
    ),
    (
        COPY,
        "<init>",
        "(Ljava/lang/String;)V",
        Some(FastChat::Init),
    ),
    (
        COPY,
        "value",
        "()Ljava/lang/String;",
        Some(FastChat::Read(0)),
    ),
    (
        COPY,
        "equals",
        "(Ljava/lang/Object;)Z",
        Some(FastChat::Read(1)),
    ),
    (COPY, "hashCode", "()I", Some(FastChat::Read(2))),
    (
        COPY,
        "toString",
        "()Ljava/lang/String;",
        Some(FastChat::Read(3)),
    ),
    (
        COPY,
        "action",
        "()Lnet/minecraft/network/chat/ClickEvent$Action;",
        None,
    ),
    (
        SHOW,
        "<init>",
        "(Lnet/minecraft/network/chat/Component;)V",
        Some(FastChat::Init),
    ),
    (
        SHOW,
        "value",
        "()Lnet/minecraft/network/chat/Component;",
        Some(FastChat::Read(0)),
    ),
    (
        SHOW,
        "equals",
        "(Ljava/lang/Object;)Z",
        Some(FastChat::Read(1)),
    ),
    (SHOW, "hashCode", "()I", Some(FastChat::Read(2))),
    (
        SHOW,
        "toString",
        "()Ljava/lang/String;",
        Some(FastChat::Read(3)),
    ),
    (
        SHOW,
        "action",
        "()Lnet/minecraft/network/chat/HoverEvent$Action;",
        None,
    ),
    // Another click event holds something else.
    (
        "net/minecraft/network/chat/ClickEvent$RunCommand",
        "<init>",
        "(Ljava/lang/String;)V",
        None,
    ),
];

fn state(digest: Option<&str>) -> State {
    let mut facts = Facts::default();
    for (owner, name, descriptor, _) in MEMBERS {
        if facts.class(owner).is_none() {
            facts.insert_class(owner, Shim::default());
        }
        facts.push_member(false, false, owner, name, descriptor);
    }
    if let Some(digest) = digest {
        facts.set_full_surface_digest(digest);
    }
    State::try_new(StdHost::with_counted_history(), facts).unwrap()
}

/// The numbers are the ones `decaf.rt.ChatEvents` switches on.
#[test]
fn numbers_match_the_runtime() {
    let source = include_str!("../../java/decaf/rt/ChatEvents.java");
    let constants = ["VALUE", "EQUALS", "HASH_CODE", "TO_STRING"];
    for (constant, (_, _, op)) in constants.iter().zip(READS) {
        let line = format!("static final int {constant} = {op};");
        assert!(source.contains(&line), "{line}");
    }
}

#[test]
fn only_the_pinned_members_are_fast() {
    let state = state(None);
    let mut rows: Vec<_> = fast_routes(&state.routes, true)
        .into_iter()
        .filter_map(|(id, fast)| match fast {
            Fast::Chat(op) => Some((id, op)),
            _ => None,
        })
        .collect();
    rows.sort_by_key(|&(id, _)| id);
    let expected: Vec<_> = (0..)
        .zip(MEMBERS)
        .filter_map(|(id, (.., op))| Some((id, op?)))
        .collect();
    assert_eq!(rows, expected);
    assert!(fast_routes(&state.routes, false).is_empty());
}

/// Facts nobody checked against the pinned surface admit none, even with its digest copied in. The
/// surface itself, and a Mixin selection not yet read, are `click_to_copy_text`'s.
#[test]
fn an_unverified_surface_admits_none() {
    for digest in [None, Some(PINNED)] {
        let mut state = state(digest);
        for (id, (owner, name, ..)) in (0..).zip(MEMBERS) {
            assert!(
                state.admits_chat_call(id).unwrap().is_none(),
                "{owner}.{name}"
            );
        }
    }
}

fn member(owner: &str, name: &str, descriptor: &str) -> MethodRef {
    MethodRef {
        owner: owner.into(),
        name: name.into(),
        descriptor: descriptor.into(),
    }
}

/// The host's two events are found by their keys, and only its own are of the event's class.
#[test]
fn a_key_does_not_make_an_event() {
    let mut host = StdHost::new();
    let text = Value::Ref(Some("42".into()));
    let literal = member(
        "net/minecraft/network/chat/Component",
        "literal",
        "(Ljava/lang/String;)Lnet/minecraft/network/chat/MutableComponent;",
    );
    let shown = host.invoke(&literal, std::slice::from_ref(&text)).unwrap();
    let show = "(Lnet/minecraft/network/chat/Component;)V";
    for (owner, descriptor, value, key) in [
        (COPY, "(Ljava/lang/String;)V", text, COPY_KEY),
        (SHOW, show, shown.clone(), SHOW_KEY),
    ] {
        let made = host
            .chat_event(&member(owner, "<init>", descriptor), &[value])
            .unwrap();
        let Value::Host(event) = &made else {
            panic!("{made:?}")
        };
        assert!(event.key().starts_with(key) && is_chat_event(&made));
        assert_eq!(event.chat_value_class(), Some(owner));
        let forged = HostRef::new(HostKind::GameValue, event.key());
        assert_eq!(forged.chat_value_class(), None);
        assert!(is_chat_event(&Value::Host(forged)));
    }
    assert!(!is_chat_event(&shown));
}

/// Every `Style` member about an event or an insertion is counted while a Mixin may change it.
/// The others keep their route.
#[test]
fn a_mixin_keeps_events_out_of_a_style() {
    const STYLE: &str = "net/minecraft/network/chat/Style";
    let click = "Lnet/minecraft/network/chat/ClickEvent;";
    let hover = "Lnet/minecraft/network/chat/HoverEvent;";
    let string = "Ljava/lang/String;";
    let mut state = state(None);
    for pending in [false, true] {
        if pending {
            state
                .backend
                .host()
                .install_game_mixins(GameMixins::Pending);
        }
        for (field, ty) in [
            ("ClickEvent", click),
            ("HoverEvent", hover),
            ("Insertion", string),
        ] {
            for call in [
                member(STYLE, &format!("with{field}"), &format!("({ty})L{STYLE};")),
                member(STYLE, &format!("get{field}"), &format!("(){ty}")),
            ] {
                let before = state.unknown_count();
                let answer = state.check_style_event_member(&call);
                assert_eq!(matches!(answer, Err(Fail::Counted)), pending, "{call:?}");
                assert_eq!(answer.is_ok(), !pending, "{call:?}");
                assert_eq!(
                    state.unknown_count() - before,
                    usize::from(pending),
                    "{call:?}"
                );
            }
        }
        let other = member(STYLE, "isBold", "()Z");
        assert!(state.check_style_event_member(&other).is_ok());
    }
}

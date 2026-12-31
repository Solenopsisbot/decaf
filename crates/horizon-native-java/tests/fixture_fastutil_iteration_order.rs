//! A fastutil collection that keeps no insertion order is not read in the
//! host's: a call that shows its order is counted.

#[path = "support/javac_fixture.rs"]
mod javac_fixture;

use horizon_native_java::{
    ExecutionBudget, Host, ItemHook, ItemOverrides, StdHost, Value, verdict::verdict,
};

const PROBE: &str = include_str!("fixtures/fastutil_iteration_order/demo/Probe.java");
const JAVA25: &str = include_str!("fixtures/fastutil_iteration_order/java25.txt");
const COUNTED: &str = include_str!("fixtures/fastutil_iteration_order/counted.txt");
const PICKS: &str = include_str!("fixtures/fastutil_iteration_order/demo/Picks.java");
const PICKS_JAVA25: &str = include_str!("fixtures/fastutil_iteration_order/picks.txt");

macro_rules! stub {
    ($path:literal, $file:literal) => {
        (
            concat!("it/unimi/dsi/fastutil/", $path, ".java"),
            include_str!(concat!(
                "fixtures/fastutil_iteration_order/platform/",
                $file,
                ".java"
            )),
        )
    };
}

const STUBS: [(&str, &str); 14] = [
    stub!(
        "objects/Object2ObjectOpenHashMap",
        "Object2ObjectOpenHashMap"
    ),
    stub!(
        "objects/Object2ObjectLinkedOpenHashMap",
        "Object2ObjectLinkedOpenHashMap"
    ),
    stub!("objects/Object2ObjectArrayMap", "Object2ObjectArrayMap"),
    stub!("objects/Object2ObjectAVLTreeMap", "Object2ObjectAVLTreeMap"),
    stub!(
        "objects/Reference2ObjectOpenHashMap",
        "Reference2ObjectOpenHashMap"
    ),
    stub!("objects/ObjectOpenHashSet", "ObjectOpenHashSet"),
    stub!("objects/ObjectLinkedOpenHashSet", "ObjectLinkedOpenHashSet"),
    stub!("objects/ObjectArraySet", "ObjectArraySet"),
    stub!("objects/ObjectArrayList", "ObjectArrayList"),
    stub!("objects/ReferenceOpenHashSet", "ReferenceOpenHashSet"),
    stub!("objects/ObjectRBTreeSet", "ObjectRBTreeSet"),
    stub!("ints/IntOpenHashSet", "IntOpenHashSet"),
    stub!("ints/IntRBTreeSet", "IntRBTreeSet"),
    stub!("ints/Int2ObjectAVLTreeMap", "Int2ObjectAVLTreeMap"),
];

/// Each row is either counted, or answers as Java does with no count. A counted
/// row marked `exact` answers as Java does as well.
fn check(fixture: &javac_fixture::Fixture) {
    let counted: Vec<&str> = COUNTED.lines().collect();
    let mut failures = Vec::new();
    for (name, expected) in JAVA25.lines().map(|line| line.split_once('=').unwrap()) {
        let mut host = fixture.jar.seed_host(StdHost::new());
        // `a>b` calls `a`, then `b` on the same host.
        let answer = name
            .split('>')
            .map(|method| {
                fixture.jar.invoke_method_with_args(
                    "demo/Probe",
                    method,
                    "()Ljava/lang/String;",
                    None,
                    &[],
                    &mut host,
                )
            })
            .last()
            .unwrap();
        let calls = host.unknown_host_calls();
        let row = counted
            .iter()
            .map(|line| line.split_once(' ').unwrap_or((line, "")))
            .find(|(counted, _)| *counted == name);
        let answers = matches!(&answer, Ok(Value::Ref(Some(text))) if text == expected);
        if row.is_some() && calls.is_empty() {
            failures.push(format!("{name}: not counted, answered {answer:?}"));
        }
        // An order read is a counted call, but no neutral answer: the values
        // behind it stay what they were.
        if row.is_some() && verdict(1, 0, host.unknown_host_call_count()) != "ran-hollow" {
            failures.push(format!("{name}: the verdict did not move"));
        }
        if row.is_some_and(|(_, mark)| mark == "exact") && host.neutral_answers() != 0 {
            failures.push(format!(
                "{name}: the order read is taken as a neutral answer"
            ));
        }
        // Any other mark names the member that must be counted, or with `-`
        // one that must not be.
        if let Some((_, mark)) = row.filter(|(_, mark)| !matches!(*mark, "" | "exact")) {
            let (member, wanted) = match mark.strip_prefix('-') {
                Some(member) => (member, false),
                None => (mark, true),
            };
            let member = format!("#{member}(");
            if calls.iter().any(|(call, _)| call.contains(&member)) != wanted {
                failures.push(format!("{name}: {mark}: {calls:?}"));
            }
        }
        if row.is_none_or(|(_, mark)| mark == "exact") && !answers
            || row.is_none() && !calls.is_empty()
        {
            failures.push(format!(
                "{name}: {answer:?}, expected {expected}; {calls:?}"
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// The picks of a natural-order tree's first or last key, which the order does
/// not decide (`fixture_fastutil_tree_picks.rs`).
const NATURAL_TREE_PICKS: [&str; 13] = [
    "first",
    "firstInt",
    "firstIntKey",
    "firstKey",
    "getFirst",
    "getLast",
    "last",
    "lastInt",
    "lastIntKey",
    "lastKey",
    "sequencedFirst",
    "sortedMapFirstKey",
    "viewGetFirst",
];

/// A pick of one element by the order is answered as any other counted call:
/// Java's answer is never built on. A `same` row takes no pick and, like a
/// natural tree's first or last key, answers as Java does.
fn check_picks(fixture: &javac_fixture::Fixture) {
    let mut failures = Vec::new();
    for (name, expected) in PICKS_JAVA25
        .lines()
        .map(|line| line.split_once('=').unwrap())
    {
        let mut host = fixture.jar.seed_host(StdHost::new());
        let answer = fixture.jar.invoke_method_with_args(
            "demo/Picks",
            name,
            "()Ljava/lang/String;",
            None,
            &[],
            &mut host,
        );
        let answers = matches!(&answer, Ok(Value::Ref(Some(text))) if text == expected);
        let as_expected = if name.starts_with("same") || NATURAL_TREE_PICKS.contains(&name) {
            answers && host.neutral_answers() == 0
        } else {
            !answers && host.neutral_answers() > 0
        };
        if !as_expected {
            failures.push(format!(
                "{name}: {answer:?}, Java {expected}; {:?}",
                host.unknown_host_calls()
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// A strict host refuses an order read as it does any counted call.
fn check_strict(fixture: &javac_fixture::Fixture) {
    for name in ["keySet", "toText", "insideCompute"] {
        let mut host = fixture
            .jar
            .seed_host(StdHost::new().with_strict_unknown_host_calls());
        let answer = fixture.jar.invoke_method_with_args(
            "demo/Probe",
            name,
            "()Ljava/lang/String;",
            None,
            &[],
            &mut host,
        );
        assert!(answer.is_err(), "{name}: {answer:?}");
        assert!(!host.unknown_host_calls().is_empty(), "{name}");
    }
}

#[test]
fn showing_the_order_of_an_unordered_fastutil_collection_is_counted() {
    let mut sources = vec![("demo/Probe.java", PROBE), ("demo/Picks.java", PICKS)];
    sources.extend(STUBS);
    let fixture = javac_fixture::Fixture::build("fastutil-iteration-order", &sources);
    check(&fixture);
    check_strict(&fixture);
    check_picks(&fixture);
}

#[test]
#[ignore = "requires the real fastutil 8.5.18 jar in FASTUTIL_JAR"]
fn showing_the_order_of_a_real_fastutil_collection_is_counted() {
    let fixture = javac_fixture::Fixture::build_with_classpath(
        "fastutil-iteration-order-real",
        &[("demo/Probe.java", PROBE), ("demo/Picks.java", PICKS)],
        javac_fixture::required_real_jar(&["FASTUTIL_JAR"]),
    );
    check(&fixture);
    check_picks(&fixture);
}

/// Stand-ins for the game and library types of the probe below.
const GAME_STUBS: [(&str, &str); 4] = [
    (
        "net/minecraft/world/item/ItemStack.java",
        "package net.minecraft.world.item; public class ItemStack {}",
    ),
    (
        "com/google/gson/Gson.java",
        "package com.google.gson; public class Gson { public String toJson(Object o) { return null; } }",
    ),
    (
        "net/minecraft/network/codec/StreamCodec.java",
        "package net.minecraft.network.codec; public interface StreamCodec<B, V> { \
         interface CodecOperation<B, S, T> { StreamCodec<B, T> apply(StreamCodec<B, S> codec); } \
         default <O> StreamCodec<B, O> apply(CodecOperation<B, V, O> op) { throw new AssertionError(); } }",
    ),
    (
        "net/minecraft/network/codec/ByteBufCodecs.java",
        "package net.minecraft.network.codec; public interface ByteBufCodecs { \
         StreamCodec<Object, String> STRING_UTF8 = null; \
         static <B, V> StreamCodec.CodecOperation<B, V, java.util.List<V>> list() { throw new AssertionError(); } }",
    ),
];

const VERDICTS: &str = r#"package demo;

import com.google.gson.Gson;
import it.unimi.dsi.fastutil.objects.ObjectLinkedOpenHashSet;
import it.unimi.dsi.fastutil.objects.ObjectOpenHashSet;
import java.util.ArrayList;
import java.util.List;
import java.util.Set;
import net.minecraft.network.codec.ByteBufCodecs;
import net.minecraft.world.item.ItemStack;

public class Probe {
    static Set<String> fill(Set<String> set) {
        set.add("bb");
        set.add("a");
        return set;
    }

    static class Config {
        final Set<String> names;

        Config(Set<String> names) {
            this.names = names;
        }
    }

    public int getBarWidth(ItemStack stack) {
        int width = 0;
        for (String name : fill(new ObjectOpenHashSet<>())) {
            width += name.length();
        }
        return width;
    }

    public static class Linked {
        public int getBarWidth(ItemStack stack) {
            int width = 0;
            for (String name : fill(new ObjectLinkedOpenHashSet<>())) {
                width += name.length();
            }
            return width;
        }
    }

    public static Object makeLinked() {
        return new Linked();
    }

    public static Object make() {
        return new Probe();
    }

    static String chosen = "";

    public static void iteratorNext() {
        chosen = fill(new ObjectOpenHashSet<>()).iterator().next();
    }

    public static void listCopy() {
        chosen = new ArrayList<>(fill(new ObjectOpenHashSet<>())).get(0);
    }

    public static void arrayCopy() {
        chosen = (String) fill(new ObjectOpenHashSet<>()).toArray()[0];
    }

    public static class Kept {
        public int getBarWidth(ItemStack stack) {
            return chosen.length();
        }
    }

    public static Object makeKept() {
        return new Kept();
    }

    public static String openJson() {
        return new Gson().toJson(new Config(fill(new ObjectOpenHashSet<>())));
    }

    public static String linkedJson() {
        return new Gson().toJson(new Config(fill(new ObjectLinkedOpenHashSet<>())));
    }

    public static Object codec() {
        return ByteBufCodecs.STRING_UTF8.apply(ByteBufCodecs.list()).apply(ByteBufCodecs.list());
    }

    public static Object openNested() {
        return List.of(fill(new ObjectOpenHashSet<>()));
    }

    public static Object linkedNested() {
        return List.of(fill(new ObjectLinkedOpenHashSet<>()));
    }
}
"#;

/// An item bar computed by a walk is not exact, nor is any later result of the
/// same host: a value the walk handed out may be anywhere in the jar's state. A
/// collection nested in what `Gson` or a stream codec writes is named by no call
/// of the jar's, and is counted too.
#[test]
fn an_order_read_moves_reports_and_nested_writes() {
    let mut sources = vec![("demo/Probe.java", VERDICTS)];
    sources.extend(STUBS);
    sources.extend(GAME_STUBS);
    let fixture = javac_fixture::Fixture::build("fastutil-order-verdicts", &sources);
    let call = |name: &str, descriptor: &str, host: &mut StdHost| {
        fixture
            .jar
            .invoke_method_with_args("demo/Probe", name, descriptor, None, &[], host)
            .unwrap_or_else(|error| panic!("{name}: {error}"))
    };
    let fresh = || fixture.jar.seed_host(StdHost::new());

    let bar = |item: &Value, owner: Option<&str>, host: &mut StdHost| {
        let overrides = ItemOverrides {
            owners: owner
                .map(|owner| (ItemHook::BarWidth, owner.to_owned()))
                .into_iter()
                .collect(),
            vanilla_base: None,
        };
        let bar = fixture
            .jar
            .item_bar(
                host,
                item,
                &overrides,
                &StdHost::empty_item_stack(),
                true,
                &ExecutionBudget::UNBOUNDED,
            )
            .expect("bar");
        assert_eq!(host.neutral_answers(), 0, "{bar:?}");
        bar
    };

    let mut host = fresh();
    for (make, owner, exact) in [
        ("makeLinked", "demo/Probe$Linked", true),
        ("make", "demo/Probe", false),
        // A walk of a linked set, after the order read on the same host.
        ("makeLinked", "demo/Probe$Linked", false),
    ] {
        let item = call(make, "()Ljava/lang/Object;", &mut host);
        let bar = bar(&item, Some(owner), &mut host);
        assert!(bar.width.is_some(), "{bar:?}");
        assert_eq!(bar.report.exact(), exact, "{make}: {bar:?}");
    }

    // A value kept from a walk and read by a later result: Java 25 keeps "a",
    // the host "bb".
    for choose in ["iteratorNext", "listCopy", "arrayCopy"] {
        let mut host = fresh();
        let item = call("makeKept", "()Ljava/lang/Object;", &mut host);
        let kept = Some("demo/Probe$Kept");
        let before = bar(&item, kept, &mut host);
        assert!(before.report.exact(), "{choose}: {before:?}");
        let mark = host.unknown_calls_mark();
        call(choose, "()V", &mut host);
        // No rewind of the counters takes the order read back.
        host.rewind_unknown_calls(mark);
        for round in 0..2 {
            let after = bar(&item, kept, &mut host);
            assert!(!after.report.exact(), "{choose} {round}: {after:?}");
        }
        assert!(host.unknown_host_call_count() > 0, "{choose}");
        // A result that runs no jar code reads the same state.
        let unhooked = bar(&item, None, &mut host);
        assert!(!unhooked.report.exact(), "{choose}: {unhooked:?}");
    }

    for (name, counted) in [("openJson", 1), ("linkedJson", 0)] {
        let mut host = fresh();
        let text = call(name, "()Ljava/lang/String;", &mut host);
        assert_eq!(
            text,
            Value::Ref(Some(r#"{"names":["bb","a"]}"#.into())),
            "{name}"
        );
        assert_eq!(host.unknown_host_call_count(), counted, "{name}");
        assert_eq!(host.neutral_answers(), 0, "{name}");
    }

    for (name, exact) in [("openNested", false), ("linkedNested", true)] {
        let mut host = fresh();
        let codec = call("codec", "()Ljava/lang/Object;", &mut host);
        let value = call(name, "()Ljava/lang/Object;", &mut host);
        let bytes = fixture
            .jar
            .encode_stream_codec_bytes(&codec, &value, &mut host)
            .expect("encode");
        assert_eq!(
            bytes.is_some(),
            exact,
            "{name}: {:?}",
            host.unknown_host_calls()
        );
        assert_eq!(host.unknown_host_call_count() == 0, exact, "{name}");
    }
}

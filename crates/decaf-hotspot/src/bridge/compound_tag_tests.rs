//! `CompoundTag` on HotSpot: a tag the mod built itself is run on the shim's own `tags` map
//! (`decaf.rt.CompoundTags`), until it crosses to the host.
//!
//! Carry On 2.12.2 keeps one inside its player attachment. Its default value is
//! `new CarryOnData(new CompoundTag())`, and every `END_SERVER_TICK` reads it through `clone()`,
//! which is `new CarryOnData(nbt.copy())`. The host counted `new CompoundTag()` and answered
//! `copy()` with an unknown value, so the copy's first `contains("type")` was refused on every
//! tick, though the tag is empty by the mod's own code.
//!
//! The test uses a real JVM and a stand-in shim with the generated stubs' shape, as
//! `list_tag_tests` does. The first probe never reaches the host. The others check that a tag
//! the host may have changed is not answered from its old contents: a member with no Java body
//! here (`putLong`), or the tag as another call's argument (`merge`), counts, and so does every
//! later read of the tag and of the compounds in it.
//!
//! `putInt` and `CustomData.of` (`own_tag_ints.rs`) follow: the data holds the tag's numbers and
//! keeps them, and every use that is not answered counts. After a counted number only constants in
//! the mod's code are kept (`TagLiteralsProbe`).
//!
//! One HotSpot VM per process, so the test runs itself in a child process.

use super::list_tag_tests::{java_sources, write_java};
use super::own_tag_ints::CUSTOM_DATA;
use super::{COMPOUND_TAG, COMPOUND_TAG_OPS, Facts, State, install, with};
use crate::facts::Shim;
use horizon_native_java::{Nbt, NbtCompound, StdHost};
use jni::JNIEnv;
use jni::objects::JString;
use std::path::Path;
use std::process::Command;

/// The routes, in the order `facts` pushes them: a route's ID is its index.
const ROUTES: &[(&str, &str)] = &[
    ("<init>", "()V"),
    ("<init>", "(Ljava/util/Map;)V"),
    ("copy", "()Lnet/minecraft/nbt/CompoundTag;"),
    ("contains", "(Ljava/lang/String;)Z"),
    ("get", "(Ljava/lang/String;)Lnet/minecraft/nbt/Tag;"),
    (
        "put",
        "(Ljava/lang/String;Lnet/minecraft/nbt/Tag;)Lnet/minecraft/nbt/Tag;",
    ),
    ("remove", "(Ljava/lang/String;)Lnet/minecraft/nbt/Tag;"),
    ("size", "()I"),
    ("isEmpty", "()Z"),
    ("getBooleanOr", "(Ljava/lang/String;Z)Z"),
    ("getIntOr", "(Ljava/lang/String;I)I"),
    (
        "getStringOr",
        "(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
    ),
    ("putInt", "(Ljava/lang/String;I)V"),
    (
        "merge",
        "(Lnet/minecraft/nbt/CompoundTag;)Lnet/minecraft/nbt/CompoundTag;",
    ),
    ("putLong", "(Ljava/lang/String;J)V"),
];

/// The routes of `CustomData` after those: whether each is static, its name and descriptor.
const DATA_ROUTES: &[(bool, &str, &str)] = &[
    (
        true,
        "of",
        "(Lnet/minecraft/nbt/CompoundTag;)Lnet/minecraft/world/item/component/CustomData;",
    ),
    (false, "isEmpty", "()Z"),
    (false, "toString", "()Ljava/lang/String;"),
    (false, "equals", "(Ljava/lang/Object;)Z"),
    (false, "hashCode", "()I"),
];

/// A static member that answers a number and that no model has.
const NUMBER: (&str, &str, &str) = ("demo/Numbers", "next", "()I");

const TAG: &str = r#"package net.minecraft.nbt;

public interface Tag {
} // Tag
"#;

/// The boxed stubs, one route each.
const COMPOUND: &str = r#"package net.minecraft.nbt;

import decaf.rt.Bridge;
import java.util.Map;

public final class CompoundTag implements Tag {
    // The real field. The shim's constructors never write it; the runtime does.
    private final Map<String, Tag> tags = null;

    public CompoundTag() { Bridge.call(0, this, new Object[0]); }
    CompoundTag(Map<String, Tag> tags) { Bridge.call(1, this, new Object[] { tags }); }
    public CompoundTag copy() { return (CompoundTag) Bridge.call(2, this, new Object[0]); }
    public boolean contains(String k) { return Bridge.unZ(Bridge.call(3, this, new Object[] { k })); }
    public Tag get(String k) { return (Tag) Bridge.call(4, this, new Object[] { k }); }
    public Tag put(String k, Tag t) { return (Tag) Bridge.call(5, this, new Object[] { k, t }); }
    public Tag remove(String k) { return (Tag) Bridge.call(6, this, new Object[] { k }); }
    public int size() { return Bridge.unI(Bridge.call(7, this, new Object[0])); }
    public boolean isEmpty() { return Bridge.unZ(Bridge.call(8, this, new Object[0])); }
    public boolean getBooleanOr(String k, boolean b) { return Bridge.unZ(Bridge.call(9, this, new Object[] { k, b })); }
    public int getIntOr(String k, int i) { return Bridge.unI(Bridge.call(10, this, new Object[] { k, i })); }
    public String getStringOr(String k, String s) { return (String) Bridge.call(11, this, new Object[] { k, s }); }
    public void putInt(String k, int i) { Bridge.call(12, this, new Object[] { k, i }); }
    public CompoundTag merge(CompoundTag t) { return (CompoundTag) Bridge.call(13, this, new Object[] { t }); }
    public void putLong(String k, long l) { Bridge.call(14, this, new Object[] { k, l }); }
} // CompoundTag
"#;

/// The generated shim's shape: final, no interface, `Object`'s methods routed.
const DATA: &str = r#"package net.minecraft.world.item.component;

import decaf.rt.Bridge;
import net.minecraft.nbt.CompoundTag;

public final class CustomData {
    private final CompoundTag tag = null;

    private CustomData() {}
    public static CustomData of(CompoundTag t) { return (CustomData) Bridge.call(15, null, new Object[] { t }); }
    public boolean isEmpty() { return Bridge.unZ(Bridge.call(16, this, new Object[0])); }
    public String toString() { return (String) Bridge.call(17, this, new Object[0]); }
    public boolean equals(Object o) { return Bridge.unZ(Bridge.call(18, this, new Object[] { o })); }
    public int hashCode() { return Bridge.unI(Bridge.call(19, this, new Object[0])); }
} // CustomData
"#;

/// Answers in Java, so the probe's dyes add no counted call of their own.
const DYE: &str = r#"package net.minecraft.world.item;

public enum DyeColor {
    WHITE, ORANGE, MAGENTA, LIGHT_BLUE, YELLOW, LIME, PINK, GRAY,
    LIGHT_GRAY, CYAN, PURPLE, BLUE, BROWN, GREEN, RED, BLACK;
    public int getId() { return ordinal(); }
} // DyeColor
"#;

const NUMBERS: &str = r#"package demo;

import decaf.rt.Bridge;

public final class Numbers {
    public static int next() { return Bridge.unI(Bridge.call(20, null, new Object[0])); }
} // Numbers
"#;

const PROBE: &str = r#"package demo;

import java.lang.reflect.Field;
import java.util.HashMap;
import net.minecraft.nbt.CompoundTag;
import net.minecraft.nbt.Tag;
import net.minecraft.world.item.component.CustomData;

public final class Probe {
    /** CarryOnData's constructor, getters and clone(), as its bytecode calls the tag. */
    static final class Data {
        final CompoundTag nbt;
        final String type;
        final boolean keyPressed;
        final int selected;
        Data(CompoundTag tag) {
            type = tag.contains("type") ? tag.getStringOr("type", "INVALID") : "INVALID";
            nbt = tag;
            keyPressed = tag.getBooleanOr("keyPressed", false);
            if (tag.contains("activeScript")) throw new AssertionError("script");
            selected = tag.getIntOr("selected", 0);
        }
        Data copy() { return new Data(nbt.copy()); }
    }

    /** Everything here is answered in Java: the test checks that nothing counts. */
    public static String own() {
        StringBuilder out = new StringBuilder();
        Data attached = new Data(new CompoundTag());
        for (int tick = 0; tick < 3; tick++) {
            Data d = attached.copy();
            out.append(d.type).append('|').append(d.keyPressed).append('|').append(d.selected)
                    .append('|').append(d.nbt != attached.nbt).append('\n');
        }
        CompoundTag t = new CompoundTag();
        CompoundTag child = new CompoundTag();
        out.append("put=").append(t.put("a", child) == null).append('|').append(t.contains("a"))
                .append('|').append(t.get("a") == child).append('|').append(t.size())
                .append('|').append(t.isEmpty()).append('|').append(t.get("b") == null).append('\n');
        CompoundTag c = t.copy();
        child.put("late", new CompoundTag());
        out.append("deep=").append(c.get("a") != child).append('|')
                .append(((CompoundTag) c.get("a")).contains("late")).append('|')
                .append(child.contains("late")).append('\n');
        out.append("remove=").append(t.remove("a") == child).append('|').append(t.isEmpty())
                .append('|').append(c.size()).append('\n');
        out.append("or=").append(t.getBooleanOr("x", true)).append('|').append(t.getIntOr("x", 7))
                .append('|').append(t.getStringOr("x", null)).append('\n');
        return out.toString();
    }

    static CompoundTag changed, argument, nested, outer;

    static String known(CompoundTag t) {
        try {
            Field f = CompoundTag.class.getDeclaredField("tags");
            f.setAccessible(true);
            return f.get(t) == null ? "unknown" : "known";
        } catch (ReflectiveOperationException e) {
            return e.toString();
        }
    }

    /** A write only the host has: the tag's old contents are no answer any more. */
    public static String write() {
        changed = new CompoundTag();
        outer = new CompoundTag();
        outer.put("in", changed);
        try {
            changed.putLong("selected", 3L);
        } catch (Throwable e) {
            // Whatever the route answers.
        }
        return known(changed) + "|" + known(outer);
    }

    public static String read() {
        try {
            changed.contains("selected");
        } catch (Throwable e) {
            // Counted, or refused.
        }
        return known(changed);
    }

    /** A compound inside is the host's to copy, and so then is the one around it. */
    public static String copy() {
        try {
            new Data(outer.copy());
        } catch (Throwable e) {
            // Counted, or refused.
        }
        return known(outer);
    }

    /** A cycle through the argument, which the walk must end on. */
    public static String argument() {
        nested = new CompoundTag();
        argument = new CompoundTag();
        argument.put("n", nested);
        nested.put("up", argument);
        try {
            new CompoundTag().merge(argument);
        } catch (Throwable e) {
            // Whatever the route answers.
        }
        return known(argument) + "|" + known(nested);
    }

    public static CustomData data;
    static CompoundTag held;

    /** Naturalist's ducklingBucketData(), then more use of the same tag. Nothing counts. */
    public static String ints() {
        CompoundTag t = new CompoundTag();
        t.putInt("Age", 1);
        t.putInt("Age", -24000);
        t.putInt("Max", Integer.MAX_VALUE);
        data = CustomData.of(t);
        boolean fresh = CustomData.of(t) != data;
        t.putInt("Age", 5);
        t.putInt("late", 6);
        return known(t) + "|" + t.size() + "|" + t.contains("Age") + "|" + t.isEmpty() + "|"
                + t.getIntOr("none", 7) + "|" + fresh + "|" + data.isEmpty();
    }

    interface Use { void on(CompoundTag t) throws Throwable; }

    /** Runs {@code use} on a tag of one int. What the route answers is not looked at. */
    static String routed(Use use) {
        held = new CompoundTag();
        held.putInt("Age", 1);
        String before = known(held);
        try {
            use.on(held);
        } catch (Throwable e) {
            // Counted, or refused.
        }
        return before + "|" + known(held);
    }

    public static String get() { return routed(t -> t.get("Age")); }
    public static String remove() { return routed(t -> t.remove("Age")); }
    public static String over() { return routed(t -> t.put("Age", new CompoundTag())); }
    public static String copy_int() { return routed(t -> t.copy()); }
    public static String unknown() { return routed(t -> { t.putLong("l", 1L); CustomData.of(t); }); }
    public static String mixed() {
        return routed(t -> { t.put("in", new CompoundTag()); CustomData.of(t); });
    }
    public static String surrogate() {
        return routed(t -> { t.putInt("\uD800", 1); CustomData.of(t); });
    }
    public static String empty() { return routed(t -> CustomData.of(new CompoundTag())); }

    /** The mod keeps this map, so no number may go in it. */
    public static String shared() throws Exception {
        HashMap<String, Tag> map = new HashMap<>();
        var constructor = CompoundTag.class.getDeclaredConstructor(java.util.Map.class);
        constructor.setAccessible(true);
        CompoundTag t = constructor.newInstance(map);
        String before = known(t);
        try {
            t.putInt("Age", 1);
        } catch (Throwable e) {
            // Counted.
        }
        return before + "|" + known(t) + "|" + map.size();
    }

    /** After counted numbers, which may be behind the one the mod puts. */
    public static String number() {
        CompoundTag before = new CompoundTag();
        before.putInt("Age", 1);
        String kept = known(before);
        int made = 0;
        try {
            // A getter that finds the entry is the host's.
            made = before.getIntOr("Age", 0);
        } catch (Throwable e) {
            // Counted, or refused.
        }
        try {
            made += Numbers.next();
        } catch (Throwable e) {
            // Counted either way.
        }
        CompoundTag after = new CompoundTag();
        try {
            after.putInt("Age", made + 1);
        } catch (Throwable e) {
            // Counted.
        }
        return kept + "|" + known(before) + "|" + known(after);
    }
} // Probe
"#;

const LITERALS: &str = include_str!("../../tests/fixtures/tags/TagLiteralsProbe.java");

/// The op numbers are the ones `decaf.rt.CompoundTags` switches on.
#[test]
fn numbers_match_the_runtime() {
    let source = include_str!("../../java/decaf/rt/CompoundTags.java");
    for (constant, name, descriptor) in [
        ("INIT", "<init>", "()V"),
        ("INIT_MAP", "<init>", "(Ljava/util/Map;)V"),
        ("COPY", "copy", "()Lnet/minecraft/nbt/CompoundTag;"),
        ("COPY", "copy", "()Lnet/minecraft/nbt/Tag;"),
        ("CONTAINS", "contains", "(Ljava/lang/String;)Z"),
        ("GET", "get", "(Ljava/lang/String;)Lnet/minecraft/nbt/Tag;"),
        (
            "PUT",
            "put",
            "(Ljava/lang/String;Lnet/minecraft/nbt/Tag;)Lnet/minecraft/nbt/Tag;",
        ),
        (
            "REMOVE",
            "remove",
            "(Ljava/lang/String;)Lnet/minecraft/nbt/Tag;",
        ),
        ("SIZE", "size", "()I"),
        ("IS_EMPTY", "isEmpty", "()Z"),
        ("GET_OR", "getBooleanOr", "(Ljava/lang/String;Z)Z"),
        ("GET_OR", "getIntOr", "(Ljava/lang/String;I)I"),
        (
            "GET_OR",
            "getStringOr",
            "(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
        ),
        ("PUT_INT", "putInt", "(Ljava/lang/String;I)V"),
    ] {
        let (_, _, op) = COMPOUND_TAG_OPS
            .iter()
            .find(|(n, d, _)| (*n, *d) == (name, descriptor))
            .unwrap_or_else(|| panic!("no row for {name}{descriptor}"));
        let line = format!("static final int {constant} = {op};");
        assert!(source.contains(&line), "{line}");
    }
    assert_eq!(COMPOUND_TAG_OPS.len(), 14);
}

#[test]
fn a_mods_own_compound_tag_runs_on_its_own_map() {
    if std::env::var_os("DECAF_COMPOUND_TAG_CHILD").is_none() {
        let name = "bridge::compound_tag_tests::a_mods_own_compound_tag_runs_on_its_own_map";
        let output = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", name, "--nocapture"])
            .env("DECAF_COMPOUND_TAG_CHILD", "1")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && stdout.contains("1 passed"),
            "{stdout}\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }
    let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let out = crate_dir.join(format!("../../scratch/compound-tag-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&out);
    let src = out.join("src");
    let classes = out.join("classes");
    std::fs::create_dir_all(&classes).unwrap();
    let mut sources = Vec::new();
    java_sources(&crate_dir.join("java/decaf/rt"), &mut sources);
    sources.push(write_java(&src, "net/minecraft/nbt/Tag.java", TAG));
    sources.push(write_java(
        &src,
        "net/minecraft/nbt/CompoundTag.java",
        COMPOUND,
    ));
    sources.push(write_java(
        &src,
        "net/minecraft/world/item/component/CustomData.java",
        DATA,
    ));
    sources.push(write_java(
        &src,
        "net/minecraft/world/item/DyeColor.java",
        DYE,
    ));
    sources.push(write_java(&src, "demo/Numbers.java", NUMBERS));
    sources.push(write_java(&src, "demo/Probe.java", PROBE));
    sources.push(write_java(&src, "decaf/rt/TagLiteralsProbe.java", LITERALS));
    let javac = Command::new("javac")
        .args(["--release", "25", "-d"])
        .arg(&classes)
        .args(&sources)
        .output()
        .unwrap();
    assert!(
        javac.status.success(),
        "javac failed:\n{}",
        String::from_utf8_lossy(&javac.stderr)
    );

    use decaf_hotspot::vm::{Vm, VmConfig};
    let mut config = VmConfig::from_env(&classes.to_string_lossy()).unwrap();
    config
        .options
        .push("--enable-native-access=ALL-UNNAMED".into());
    let vm = Vm::create(&config).unwrap();
    let mut attachment = vm.attach().unwrap();
    // SAFETY: every JNI reference the test makes is released before detaching.
    let mut env = unsafe { attachment.raw_env() };
    let result = super::scope(&mut env, |env| -> Result<(), String> {
        crate::sandbox::register(env)?;
        let mut facts = Facts::default();
        facts.insert_class(COMPOUND_TAG, Shim::default());
        for (name, descriptor) in ROUTES {
            facts.push_member(false, false, COMPOUND_TAG, name, descriptor);
        }
        facts.insert_class(CUSTOM_DATA, Shim::default());
        for (is_static, name, descriptor) in DATA_ROUTES {
            facts.push_member(false, *is_static, CUSTOM_DATA, name, descriptor);
        }
        let (owner, name, descriptor) = NUMBER;
        facts.insert_class(owner, Shim::default());
        facts.push_member(false, true, owner, name, descriptor);
        let state = State::try_new(StdHost::with_counted_history(), facts)?;
        let session = install(state);

        let mut probe = |method: &str| -> String {
            let ran = env
                .call_static_method("demo/Probe", method, "()Ljava/lang/String;", &[])
                .and_then(|v| v.l());
            assert!(
                ran.is_ok(),
                "Probe.{method} threw: {}",
                crate::java_error(env)
            );
            env.get_string(&JString::from(ran.unwrap())).unwrap().into()
        };
        let counted = || with(|s| s.backend.host().unknown_host_call_count());
        assert_eq!(
            probe("own"),
            "INVALID|false|0|true\n\
             INVALID|false|0|true\n\
             INVALID|false|0|true\n\
             put=true|true|true|1|false|true\n\
             deep=true|false|true\n\
             remove=true|true|1\n\
             or=true|7|null\n",
        );
        assert_eq!(counted(), 0, "the host counted a call");
        assert!(
            with(|s| s.raised.is_empty()),
            "refusals raised: {:?}",
            with(|s| s.raised.clone())
        );
        // Each of these reaches the host, and is counted there.
        for (method, expected) in [
            ("write", "unknown|known"),
            ("read", "unknown"),
            ("copy", "unknown"),
            ("argument", "unknown|unknown"),
        ] {
            let before = counted();
            assert_eq!(probe(method), expected, "{method}");
            assert!(counted() > before, "{method} did not go to its route");
        }

        let before = (counted(), with(|s| s.raised.len()));
        assert_eq!(probe("ints"), "known|3|true|false|7|true|false");
        let after = (counted(), with(|s| s.raised.len()));
        assert_eq!(after, before, "an own int counted or refused");
        // What is not answered counts, once the tag was known up to that call. `number` is last:
        // no later `putInt` of a number the code does not show is kept.
        for (method, expected) in [
            ("get", "known|unknown"),
            ("remove", "known|unknown"),
            ("over", "known|unknown"),
            ("copy_int", "known|unknown"),
            ("unknown", "known|unknown"),
            ("mixed", "known|unknown"),
            ("surrogate", "known|unknown"),
            ("empty", "known|known"),
            ("shared", "known|unknown|0"),
            ("number", "known|unknown|unknown"),
        ] {
            let before = counted();
            assert_eq!(probe(method), expected, "{method}");
            assert!(counted() > before, "{method} did not go to its route");
        }

        // The data kept what the tag held when `of` ran.
        let data = env
            .get_static_field("demo/Probe", "data", format!("L{CUSTOM_DATA};"))
            .and_then(|v| v.l())
            .map_err(|_| crate::java_error(env))?;
        with(|s| {
            let value = s
                .decode_value(env, &data, &format!("L{CUSTOM_DATA};"))
                .unwrap();
            assert_eq!(
                s.backend.host().custom_data_contents(&value),
                Some(&NbtCompound::from([
                    ("Age".into(), Nbt::Int(-24000)),
                    ("Max".into(), Nbt::Int(i32::MAX)),
                ]))
            );
        });

        // A counted number came before all of these.
        assert!(with(|s| s.backend.host().counted_call_gave_a_number()));
        let literals = |env: &mut JNIEnv, method: &str| -> String {
            let ran = env
                .call_static_method(
                    "decaf/rt/TagLiteralsProbe",
                    method,
                    "()Ljava/lang/String;",
                    &[],
                )
                .and_then(|v| v.l());
            assert!(
                ran.is_ok(),
                "TagLiteralsProbe.{method} threw: {}",
                crate::java_error(env)
            );
            env.get_string(&JString::from(ran.unwrap())).unwrap().into()
        };
        // Nothing is recorded yet.
        let before = counted();
        literals(env, "duck");
        assert!(counted() > before, "duck was kept without a proof");
        assert_eq!(literals(env, "record"), "recorded");
        for method in [
            "computed",
            "sum",
            "named",
            "parameter",
            "chosen",
            "returned",
            "looped",
            "skipped",
            "handed",
            "stored",
            "given",
            "unrecorded",
            // Proven, but these facts are not the pinned surface, so no dye's id is exact.
            // `gamemodel_carriers` keeps them on the pinned one.
            "brown",
            "named_dye",
            "any_dye",
            "chosen_dye",
            "two_steps",
            "replaced",
            "ordinal",
            "shifted",
        ] {
            let before = counted();
            literals(env, method);
            assert!(counted() > before, "{method} did not go to its route");
        }
        for (method, expected) in [
            ("duck", vec![("Age", -24000)]),
            ("several", vec![("Age", 2), ("Max", i32::MAX)]),
        ] {
            let before = (counted(), with(|s| s.raised.len()));
            assert_eq!(literals(env, method), "answered", "{method}");
            let after = (counted(), with(|s| s.raised.len()));
            assert_eq!(after, before, "{method} counted or refused");
            let data = env
                .get_static_field(
                    "decaf/rt/TagLiteralsProbe",
                    "data",
                    format!("L{CUSTOM_DATA};"),
                )
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            with(|s| {
                let value = s
                    .decode_value(env, &data, &format!("L{CUSTOM_DATA};"))
                    .unwrap();
                let expected: NbtCompound = expected
                    .into_iter()
                    .map(|(key, number)| (key.into(), Nbt::Int(number)))
                    .collect();
                assert_eq!(
                    s.backend.host().custom_data_contents(&value),
                    Some(&expected),
                    "{method}"
                );
            });
        }
        drop(session);
        Ok(())
    });
    attachment.detach().unwrap();
    // SAFETY: the test's only attachment is detached.
    unsafe { vm.destroy() }.unwrap();
    let _ = std::fs::remove_dir_all(&out);
    result.unwrap();
}

use super::*;
use crate::runtime::mixin_handlers::testing::javac;

const NAME: &str = "net/minecraft/core/Thing#name:Ljava/lang/String;";
const COUNT: &str = "net/minecraft/core/Thing#count:I";

/// The game's class, and a library that takes a field's name.
const GAME: &[(&str, &str)] = &[
    (
        "net/minecraft/core/Thing.java",
        "package net.minecraft.core; public class Thing { public String name; public static int count; public static void say(String text) {} }",
    ),
    (
        "lib/Fields.java",
        "package lib; public class Fields { public static void set(Object on, String field) {} }",
    ),
];

/// What a scan of the one mod class `source` says of [`NAME`] and [`COUNT`].
fn scanned(sources: &[(&str, &str)]) -> Result<FieldStores, String> {
    let all: Vec<(&str, &str)> = GAME.iter().chain(sources).copied().collect();
    let classes = javac("field-stores", &all).expect("javac required for field_stores tests");
    let mut scan = FieldScan::new(&[NAME.to_owned(), COUNT.to_owned()]);
    // Half in one worker, half in another.
    let mut other = scan.clone();
    for (at, (name, bytes)) in classes.iter().enumerate() {
        if name.starts_with("mod/") {
            let worker = if at % 2 == 0 { &mut scan } else { &mut other };
            worker.add(&format!("{name}.class"), bytes);
        }
    }
    scan.merge(other);
    scan.finish()
}

#[test]
fn a_store_is_found_by_the_owner_and_by_every_class_that_inherits_the_field() {
    let rows = [
        ("t.name = \"x\";", vec![NAME]),
        ("Thing.count++;", vec![COUNT]),
        ("String s = t.name; int i = Thing.count;", vec![]),
        ("new Sub().name = \"x\";", vec![NAME]),
        ("new Own().name = \"x\";", vec![]),
        ("new Under().name = \"x\";", vec![]),
        ("new Alone().name = \"x\";", vec![]),
    ];
    for (body, stored) in rows {
        let source = format!(
            "package mod; import net.minecraft.core.Thing; public class M {{ static void m(Thing t) {{ {body} }} }} class Sub extends Thing {{}} class Own extends Thing {{ String name; }} class Under extends Own {{}} class Alone {{ String name; }}"
        );
        let found = scanned(&[("mod/M.java", &source)]).unwrap();
        let expected: BTreeSet<String> = stored.into_iter().map(str::to_owned).collect();
        assert_eq!(found.direct, expected, "{body}");
        assert!(found.reflective.is_empty(), "{body}: {found:?}");
    }
}

/// Reflection needs the field's name. A string that goes to nothing which looks a field up by it
/// or derives a new String is another use of the word.
#[test]
fn a_field_name_beside_its_class_is_a_store_unless_the_text_is_spent() {
    let rows = [
        ("Thing.class.getDeclaredField(\"name\");", true),
        ("lib.Fields.set(t, \"name\");", true),
        ("String s = \"name\"; lib.Fields.set(t, s);", true),
        ("lib.Fields.set(t, b ? \"name\" : \"other\");", true),
        ("KEPT = \"name\";", true),
        ("handed(\"name\", t);", true),
        ("given(t, \"name\", 1L);", true),
        ("Thing.say(\"name\");", false),
        ("java.util.Objects.requireNonNull(t, \"name\");", false),
        ("java.util.Objects.requireNonNull(\"name\");", true),
        // B-W4: StringBuilder builds a String at run time and is NOT a terminal sink.
        ("new StringBuilder().append(\"name\").append(t);", true),
        ("said(\"name\", t);", false),
        ("said(t.name, \"name\");", false),
        ("open(\"name\");", true),
        ("lib.Fields.set(t, \"other\");", false),
    ];
    for (body, stored) in rows {
        let source = format!(
            "package mod; import net.minecraft.core.Thing; public class M {{ static String KEPT; static void m(Thing t, boolean b) throws Exception {{ {body} }} \
             private static void handed(String name, Thing t) {{ lib.Fields.set(t, name); }} \
             private static void given(Thing t, String name, long n) {{ if (n > 0) lib.Fields.set(t, name); }} \
             private static void said(String name, Object o) {{ Thing.say(name); }} \
             public static void again(String name) {{ said(name, null); }} \
             void open(M m) {{ }} static void open(String name) {{ new M().over(name); }} void over(String name) {{ }} }}"
        );
        let found = scanned(&[("mod/M.java", &source)]).unwrap();
        assert_eq!(found.contains(NAME), stored, "{body}");
    }
    // Without the class beside it, the name says nothing about this field.
    let alone =
        "package mod; public class M { static void m(Object t) { lib.Fields.set(t, \"name\"); } }";
    assert_eq!(
        scanned(&[("mod/M.java", alone)]),
        Ok(FieldStores::default())
    );
    // The class may be named by a text too.
    let text = "package mod; public class M { static void m() throws Exception { Class.forName(\"net.minecraft.core.Thing\").getDeclaredField(\"name\"); } }";
    assert!(scanned(&[("mod/M.java", text)]).unwrap().contains(NAME));
}

/// The names of a record's components are texts of its `toString`.
#[test]
fn a_records_component_names_are_no_stores() {
    let source = "package mod; public record M(net.minecraft.core.Thing t, String name) { }";
    assert_eq!(
        scanned(&[("mod/M.java", source)]),
        Ok(FieldStores::default())
    );
}

#[test]
fn a_class_that_cannot_be_read_leaves_every_field_unknown() {
    let fields = [NAME.to_owned()];
    let bad = [0xCA, 0xFE, 0xBA, 0xBE, 0, 0];
    let mut scan = FieldScan::new(&fields);
    scan.add("mod/Text.class", b"no class at all");
    scan.add("module-info.class", &bad);
    scan.add("META-INF/versions/9/module-info.class", &bad);
    assert_eq!(scan.clone().finish(), Ok(FieldStores::default()));
    scan.add("mod/Bad.class", &bad);
    assert!(scan.finish().is_err());
    assert!(FieldScan::new(&["mod/M".to_owned()]).finish().is_err());
}

#[test]
fn bw4_reflective_dynamic_string_varhandle_unsafe_and_updater_count() {
    let cases = [
        (
            "StringBuilder computed field name",
            "Thing.class.getDeclaredField(new StringBuilder().append(\"na\").append(\"me\").toString());",
        ),
        (
            "Class.getDeclaredFields enumeration",
            "Thing.class.getDeclaredFields();",
        ),
        (
            "String.intern not a terminal sink",
            "lib.Fields.set(t, \"name\".intern());",
        ),
        (
            "MethodHandles.Lookup.findVarHandle dynamic name",
            "java.lang.invoke.MethodHandles.lookup().findVarHandle(Thing.class, dyn, String.class);",
        ),
        // Further inputs of the same kind: AtomicReferenceFieldUpdater & findSetter with dynamic name.
        (
            "AtomicReferenceFieldUpdater.newUpdater",
            "java.util.concurrent.atomic.AtomicReferenceFieldUpdater.newUpdater(Thing.class, String.class, dyn);",
        ),
        (
            "MethodHandles.Lookup.findSetter dynamic name",
            "java.lang.invoke.MethodHandles.lookup().findSetter(Thing.class, dyn, String.class);",
        ),
        (
            "Decoy non-game Class literal before unknown target.getDeclaredField(dyn)",
            "Object.class.getName(); cls.getDeclaredField(dyn);",
        ),
    ];
    for (label, body) in cases {
        let source = format!(
            "package mod; import net.minecraft.core.Thing; public class M {{ static void m(Thing t, Class<?> cls, String dyn) throws Throwable {{ {body} }} }}"
        );
        let found = scanned(&[("mod/M.java", &source)]).unwrap();
        assert!(
            found.may_store(
                "net/minecraft/core/Thing",
                "name",
                "Ljava/lang/String;",
                false
            ),
            "B-W4: {label} was missed by FieldScan for final field (got {found:?})"
        );
    }
}

use super::*;
use crate::runtime::mixin_handlers::testing::javac;

const NAME: &str = "net/minecraft/core/Thing#name:Ljava/lang/String;";
const COUNT: &str = "net/minecraft/core/Thing#count:I";
const VALUES: &str = "net/minecraft/core/Thing#VALUES:[Ljava/lang/String;";

/// The game's class, and a library that takes a field's name.
const GAME: &[(&str, &str)] = &[
    (
        "net/minecraft/core/Thing.java",
        "package net.minecraft.core; public class Thing { public String name; public static int count; public static final String[] VALUES = new String[1]; public static void say(String text) {} }",
    ),
    (
        "lib/Fields.java",
        "package lib; public class Fields { public static void set(Object on, String field) {} }",
    ),
    (
        "org/apache/commons/lang3/reflect/FieldUtils.java",
        "package org.apache.commons.lang3.reflect; public class FieldUtils { public static void writeField(Object target, String fieldName, Object value, boolean forceAccess) {} public static void writeStaticField(Class<?> cls, String fieldName, Object value, boolean forceAccess) {} }",
    ),
];

/// What a scan of the one mod class `source` says of [`NAME`], [`COUNT`], and [`VALUES`].
fn scanned(sources: &[(&str, &str)]) -> Result<FieldStores, String> {
    let all: Vec<(&str, &str)> = GAME.iter().chain(sources).copied().collect();
    let classes = javac("field-stores", &all).expect("javac required for field_stores tests");
    let mut scan = FieldScan::new(&[NAME.to_owned(), COUNT.to_owned(), VALUES.to_owned()]);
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

/// Build a minimal valid Java 11 class file whose constant pool holds a `CONSTANT_Dynamic`
/// (tag 17) referencing `ConstantBootstraps.fieldVarHandle(Lookup, String, Class, Class, Class)`
/// for `(declaring_class, field_name)`.
fn class_with_condy_field_varhandle(declaring_class: &str, field_name: &str) -> Vec<u8> {
    let mut out = Vec::new();
    let u2 = |buf: &mut Vec<u8>, v: u16| buf.extend_from_slice(&v.to_be_bytes());
    let u4 = |buf: &mut Vec<u8>, v: u32| buf.extend_from_slice(&v.to_be_bytes());
    let put_utf8 = |buf: &mut Vec<u8>, s: &str| {
        buf.push(1);
        buf.extend_from_slice(&(s.len() as u16).to_be_bytes());
        buf.extend_from_slice(s.as_bytes());
    };
    out.extend_from_slice(&[0xCA, 0xFE, 0xBA, 0xBE]);
    u2(&mut out, 0); // minor
    u2(&mut out, 55); // major (Java 11, supports ConstantDynamic tag 17)
    u2(&mut out, 21); // constant_pool_count
    put_utf8(&mut out, "mod/Condy"); // 1
    out.push(7); u2(&mut out, 1); // 2
    put_utf8(&mut out, "java/lang/Object"); // 3
    out.push(7); u2(&mut out, 3); // 4
    put_utf8(&mut out, "BootstrapMethods"); // 5
    put_utf8(&mut out, "java/lang/invoke/ConstantBootstraps"); // 6
    out.push(7); u2(&mut out, 6); // 7
    put_utf8(&mut out, "fieldVarHandle"); // 8
    put_utf8(
        &mut out,
        "(Ljava/lang/invoke/MethodHandles$Lookup;Ljava/lang/String;Ljava/lang/Class;Ljava/lang/Class;Ljava/lang/Class;)Ljava/lang/invoke/VarHandle;",
    ); // 9
    out.push(12); u2(&mut out, 8); u2(&mut out, 9); // 10
    out.push(10); u2(&mut out, 7); u2(&mut out, 10); // 11
    out.push(15); out.push(6); u2(&mut out, 11); // 12
    put_utf8(&mut out, declaring_class); // 13
    out.push(7); u2(&mut out, 13); // 14
    put_utf8(&mut out, "java/lang/String"); // 15
    out.push(7); u2(&mut out, 15); // 16
    put_utf8(&mut out, field_name); // 17
    put_utf8(&mut out, "Ljava/lang/invoke/VarHandle;"); // 18
    out.push(12); u2(&mut out, 17); u2(&mut out, 18); // 19
    out.push(17); u2(&mut out, 0); u2(&mut out, 19); // 20: CONSTANT_Dynamic

    u2(&mut out, 0x0021); // access_flags
    u2(&mut out, 2); // this_class
    u2(&mut out, 4); // super_class
    u2(&mut out, 0); // interfaces_count
    u2(&mut out, 0); // fields_count
    u2(&mut out, 0); // methods_count
    u2(&mut out, 1); // attributes_count (BootstrapMethods)
    u2(&mut out, 5); // attribute_name_index = "BootstrapMethods"
    u4(&mut out, 10); // attribute_length = 2 + 2 + 2 + 2*2
    u2(&mut out, 1); // num_bootstrap_methods
    u2(&mut out, 12); // bootstrap_method_ref
    u2(&mut out, 2); // num_bootstrap_arguments
    u2(&mut out, 14); // arg0: declaring_class
    u2(&mut out, 16); // arg1: fieldType (String)
    out
}

#[test]
fn b4_stack_offsets_reflection_helpers_condy_arrays_and_unsafe_count() {
    // 1. Stack-offset bug across EVERY Lookup/AtomicFieldUpdater argument order, including
    //    the reviewer's exact input `findVarHandle(cls, dyn, Class.forName("java.lang.String"))`.
    let offset_cases = [
        (
            "findVarHandle multi-instr type (reviewer exact B4 input)",
            "java.lang.invoke.MethodHandles.lookup().findVarHandle(cls, dyn, Class.forName(\"java.lang.String\"));",
        ),
        (
            "findVarHandle exact owner/name with multi-instr type",
            "java.lang.invoke.MethodHandles.lookup().findVarHandle(Thing.class, \"name\", Class.forName(\"java.lang.String\"));",
        ),
        (
            "findVarHandle multi-instr owner with dyn name",
            "java.lang.invoke.MethodHandles.lookup().findVarHandle(Class.forName(\"net.minecraft.core.Thing\"), dyn, String.class);",
        ),
        (
            "findStaticVarHandle multi-instr type",
            "java.lang.invoke.MethodHandles.lookup().findStaticVarHandle(cls, dyn, Class.forName(\"java.lang.String\"));",
        ),
        (
            "findSetter multi-instr type",
            "java.lang.invoke.MethodHandles.lookup().findSetter(cls, dyn, Class.forName(\"java.lang.String\"));",
        ),
        (
            "findStaticSetter multi-instr type",
            "java.lang.invoke.MethodHandles.lookup().findStaticSetter(cls, dyn, Class.forName(\"java.lang.String\"));",
        ),
        (
            "AtomicReferenceFieldUpdater multi-instr vclass",
            "java.util.concurrent.atomic.AtomicReferenceFieldUpdater.newUpdater(Thing.class, Class.forName(\"java.lang.String\"), dyn);",
        ),
        (
            "AtomicIntegerFieldUpdater multi-instr tclass",
            "java.util.concurrent.atomic.AtomicIntegerFieldUpdater.newUpdater(Class.forName(\"net.minecraft.core.Thing\"), dyn);",
        ),
        // 2. Method.invoke, Lookup.findVirtual / findStatic, reflection helper libraries (FieldUtils).
        (
            "Class.getDeclaredMethod + Method.invoke (reviewer B4 input)",
            "Class.class.getDeclaredMethod(\"getDeclaredField\", String.class).invoke(cls, dyn);",
        ),
        (
            "Lookup.findVirtual on java.lang.Class",
            "java.lang.invoke.MethodHandles.lookup().findVirtual(Class.class, \"getDeclaredField\", java.lang.invoke.MethodType.methodType(java.lang.reflect.Field.class, String.class));",
        ),
        (
            "Lookup.findStatic on external FieldUtils",
            "java.lang.invoke.MethodHandles.lookup().findStatic(org.apache.commons.lang3.reflect.FieldUtils.class, \"writeField\", java.lang.invoke.MethodType.methodType(void.class, Object.class, String.class, Object.class, boolean.class));",
        ),
        (
            "commons-lang3 FieldUtils.writeField dynamic name (reviewer B4 input)",
            "org.apache.commons.lang3.reflect.FieldUtils.writeField(t, dyn, \"x\", true);",
        ),
        (
            "commons-lang3 FieldUtils.writeStaticField exact owner dynamic name",
            "org.apache.commons.lang3.reflect.FieldUtils.writeStaticField(Thing.class, dyn, \"x\", true);",
        ),
        // 3. N-W5: real sun.misc.Unsafe usage (not merely named in test title).
        (
            "sun.misc.Unsafe objectFieldOffset + putObject (N-W5)",
            "sun.misc.Unsafe u = null; long off = u.objectFieldOffset(Thing.class.getDeclaredFields()[0]); u.putObject(t, off, \"x\");",
        ),
        (
            "sun.misc.Unsafe putObject alone without Class.getDeclaredField (N-W5)",
            "sun.misc.Unsafe u = null; u.putObject(t, 16L, \"x\");",
        ),
    ];
    for (label, body) in offset_cases {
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
            "B4: {label} was missed by FieldScan (got {found:?})"
        );
    }

    // 4. Static final array element stores (direct getstatic+aastore, Array.set, arrayElementVarHandle).
    let array_cases = [
        (
            "Direct aastore into static final array (reviewer B4 input)",
            "Thing.VALUES[0] = \"x\";",
        ),
        (
            "Inherited getstatic + aastore into static final array",
            "Sub.VALUES[0] = \"x\";",
        ),
        (
            "java.lang.reflect.Array.set",
            "java.lang.reflect.Array.set(arr, 0, \"x\");",
        ),
        (
            "MethodHandles.arrayElementVarHandle(Object[].class) (covariant array)",
            "java.lang.invoke.MethodHandles.arrayElementVarHandle(Object[].class);",
        ),
        (
            "MethodHandles.Lookup.findStaticGetter on static final array",
            "java.lang.invoke.MethodHandles.lookup().findStaticGetter(Thing.class, \"VALUES\", String[].class);",
        ),
    ];
    for (label, body) in array_cases {
        let source = format!(
            "package mod; import net.minecraft.core.Thing; public class M {{ static void m(Object arr) throws Throwable {{ {body} }} }} class Sub extends Thing {{}}"
        );
        let found = scanned(&[("mod/M.java", &source)]).unwrap();
        assert!(
            found.may_store(
                "net/minecraft/core/Thing",
                "VALUES",
                "[Ljava/lang/String;",
                false
            ),
            "B4: {label} was missed for static final array (got {found:?})"
        );
    }

    // 5. ConstantDynamic (tag 17) -> ConstantBootstraps.fieldVarHandle.
    let condy_bytes = class_with_condy_field_varhandle("net/minecraft/core/Thing", "name");
    let mut scan = FieldScan::new(&[NAME.to_owned(), COUNT.to_owned(), VALUES.to_owned()]);
    scan.add("mod/Condy.class", &condy_bytes);
    let found = scan.finish().unwrap();
    assert!(
        found.may_store(
            "net/minecraft/core/Thing",
            "name",
            "Ljava/lang/String;",
            false
        ),
        "B4: ConstantBootstraps.fieldVarHandle condy must record Thing#name (got {found:?})"
    );
    assert!(
        !found.may_store("net/minecraft/core/Thing", "count", "I", false),
        "B4: exact condy for Thing#name should not poison unrelated Thing#count (got {found:?})"
    );

    // 6. Negative precision check: findVarHandle on a non-game mod class does NOT poison Thing.
    let clean_mod = "package mod; public class M { String local; static void m() throws Throwable { java.lang.invoke.MethodHandles.lookup().findVarHandle(M.class, \"local\", String.class); java.lang.invoke.MethodHandles.lookup().findVirtual(M.class, \"m\", java.lang.invoke.MethodType.methodType(void.class)); } }";
    let clean = scanned(&[("mod/M.java", clean_mod)]).unwrap();
    assert!(
        !clean.may_store(
            "net/minecraft/core/Thing",
            "name",
            "Ljava/lang/String;",
            false
        ),
        "B4: exact non-game Lookup on scanned mod class should not poison Thing#name (got {clean:?})"
    );
}

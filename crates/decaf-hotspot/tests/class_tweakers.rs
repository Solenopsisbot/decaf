//! Realpack-r22, class tweakers (docs/hotspot/fabric.md, "Class tweakers"): a site a mod's
//! access widener or class tweaker makes run on Fabric, which the vanilla-flagged shim surface
//! would fail, is counted or refused on HotSpot, never an error nothing records.
//!
//! The surface (`tests/class_tweakers/`):
//! - `game/` is the game as Decaf's surface has it, with vanilla access: a private static
//!   method (Jade's `GameRules.registerInteger`), a private and a final field, a protected and
//!   a final method, a package-private class, a final class, a class without the injected
//!   interface and an enum without the extended constant. Generate its facts and shim jar together
//!   with `ShimGen --full`, preserving the access flags and the field accessor index.
//! - `api/` is a separate compile-time surface. Its enum initializes C, while the pinned
//!   Loader visitor alone adds a field that defaults to null.
//! - `mod.classtweaker` is the mod's tweaker (Fabric Loader 0.20.1's format), named by the
//!   jar's `fabric.mod.json` `accessWidener`.
//!
//! Every scenario runs twice: with the tweaker, and with the same classes but no tweaker. The
//! second run is Decaf's behaviour before r22 and pins what the first changes: the raw error,
//! or a silent wrong answer (`caught`, `class_instance`).
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

struct Surface {
    dir: PathBuf,
}

fn surface() -> &'static Surface {
    static SURFACE: OnceLock<Surface> = OnceLock::new();
    SURFACE.get_or_init(|| {
        let dir = std::env::temp_dir().join(format!("decaf-class-tweakers-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        build_surface(&dir);
        Surface { dir }
    })
}

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/class_tweakers")
}

/// What one run of a scenario must show.
struct Expect {
    /// Sorted `unknown_host_calls`, exactly one execution per key.
    counted: &'static [&'static str],
    /// Text the single failure must contain, or None for no failed entrypoint.
    failed: Option<&'static str>,
}

const fn clean(counted: &'static [&'static str]) -> Expect {
    Expect {
        counted,
        failed: None,
    }
}

const fn fails(text: &'static str) -> Expect {
    Expect {
        counted: &[],
        failed: Some(text),
    }
}

const REGISTER: &str = "game/Rules#registerInteger(Ljava/lang/String;I)I";
const SLOT: &str = "game/Rules#SLOT:Ljava/lang/Object;";
const RULES_INIT: &str = "game/Rules#<init>()V";
const SLOT_READ: &str = "game/Rules#SLOTLjava/lang/Object;";
const LABEL: &str = "game/Rules#label:Ljava/lang/String;";
const TICK: &str = "game/Entity#tick()V";
const PEEK: &str = "game/Secret#peek()I";
const EXTRA: &str = "game/Item#extra()I";
const MODE_C: &str = "game/Mode#C:Lgame/Mode;";
const VALUES: &str = "game/Mode#values()[Lgame/Mode;";

const PAYLOAD: &str = "game/Rules#payload:Ljava/lang/Object;";

const fn used_payload(site: &'static str) -> Expect {
    Expect {
        counted: &[PAYLOAD],
        failed: Some(site),
    }
}

/// Each scenario: its name, the body of `onInitialize`, the run with the tweaker, and the run
/// without it.
fn scenarios() -> Vec<(&'static str, &'static str, Expect, Expect)> {
    vec![
        // Jade's case: a private static method an `accessible method` row widens.
        (
            "widened",
            "KEPT = Rules.registerInteger(\"x\", 5);",
            clean(&[REGISTER]),
            fails("IllegalAccessError"),
        ),
        // The gap the coordinator named: a mod that catches the error ran clean on a wrong
        // answer, and nothing was counted.
        (
            "caught",
            "try { KEPT = Rules.registerInteger(\"x\", 5); } catch (IllegalAccessError e) { KEPT = e; }",
            clean(&[REGISTER]),
            clean(&[]),
        ),
        // No row widens `hidden`: Fabric fails the same way, so the error stays.
        (
            "unwidened",
            "KEPT = Rules.hidden();",
            fails("IllegalAccessError"),
            fails("IllegalAccessError"),
        ),
        (
            "mutable_put",
            "Rules.SLOT = \"x\";",
            clean(&[SLOT]),
            fails("IllegalAccessError"),
        ),
        (
            "mutable_readback",
            "Rules.SLOT = \"x\"; KEPT = Rules.SLOT;",
            clean(&[SLOT, SLOT_READ]),
            fails("IllegalAccessError"),
        ),
        (
            "private_field",
            "KEPT = new Rules().label;",
            Expect {
                counted: &[RULES_INIT, LABEL],
                failed: Some(
                    "unknown value from counted host call game/Rules#label:Ljava/lang/String; was used",
                ),
            },
            Expect {
                counted: &[RULES_INIT],
                failed: Some("IllegalAccessError"),
            },
        ),
        (
            "protected_call",
            "new Entity().tick();",
            clean(&[TICK]),
            fails("IllegalAccessError"),
        ),
        // A subclass may call a protected method only on its own kind (JVMS 4.10.1.8); on
        // another `Entity` only the widened, public method runs.
        (
            "protected_receiver",
            "new OtherSub().other(new Entity());",
            clean(&[TICK]),
            fails("VerifyError"),
        ),
        // ... and on itself it always runs: nothing to count.
        (
            "protected_own",
            "Sub s = new Sub(); s.own(); s.sup(); if (s.ticks != 2) throw new AssertionError();",
            clean(&[]),
            clean(&[]),
        ),
        (
            "final_override",
            "KEPT = new Aged();",
            fails(
                "overrides final game/Entity#age()I, which only a class tweaker makes extendable",
            ),
            fails("overrides final method"),
        ),
        (
            "final_class",
            "KEPT = new Open();",
            fails("extends final game/Sealed, which only a class tweaker makes extendable"),
            fails("final class"),
        ),
        (
            "closed_class_call",
            "KEPT = Secret.peek();",
            clean(&[PEEK]),
            fails("IllegalAccessError"),
        ),
        (
            "closed_class_new",
            "KEPT = new Secret();",
            fails("class tweaker accessible class game/Secret"),
            fails("IllegalAccessError"),
        ),
        // A call the mod compiled against the injected interface's default method, through
        // the game class: it resolves nowhere on the surface.
        (
            "injected_call",
            "KEPT = new Item().extra();",
            clean(&[EXTRA]),
            fails("NoSuchMethodError"),
        ),
        // Through the interface itself: the receiver is a game object without it.
        (
            "injected_interface",
            "Extra e = new Item(); KEPT = e.extra();",
            fails("class tweaker inject-interface fixture/Extra on game/Item"),
            fails("IncompatibleClassChangeError"),
        ),
        // A mod's own implementation passes the guard.
        (
            "injected_own",
            "Extra e = new Own(); KEPT = e.extra(); KEPT = (Extra) (Object) new Own();",
            clean(&[]),
            clean(&[]),
        ),
        (
            "enum_constant",
            "KEPT = Mode.C;",
            Expect {
                counted: &[MODE_C],
                failed: Some(
                    "unknown value from counted host call game/Mode#C:Lgame/Mode; was used",
                ),
            },
            fails("NoSuchFieldError"),
        ),
        (
            "enum_present",
            "if (Mode.A == null || Mode.A == Mode.B) throw new AssertionError();",
            clean(&[]),
            clean(&[]),
        ),
        // Conservatively count generated lookups when an extension field is missing.
        (
            "enum_values",
            "Mode[] v = Mode.values(); if (v.length != 2 || v[0] != Mode.A || v[1] != Mode.B) throw new AssertionError();",
            // An array cannot carry a placeholder. The counted call refuses at return.
            Expect {
                counted: &[VALUES],
                failed: Some(
                    "unknown value from counted host call game/Mode#values()[Lgame/Mode; was used",
                ),
            },
            clean(&[]),
        ),
        (
            "private_constructor",
            "KEPT = new Entity(4);",
            fails("class tweaker method game/Entity#<init>(I)V"),
            fails("IllegalAccessError"),
        ),
        (
            "closed_field",
            "try { KEPT = Secret.FLAG; } catch (IllegalAccessError e) { KEPT = e; }",
            clean(&["game/Secret#FLAG:I"]),
            clean(&[]),
        ),
        (
            "still_private_field",
            "KEPT = Secret.hidden;",
            fails("IllegalAccessError"),
            fails("IllegalAccessError"),
        ),
        (
            "still_private_method",
            "KEPT = Secret.hidden();",
            fails("IllegalAccessError"),
            fails("IllegalAccessError"),
        ),
        (
            "protected_super_field",
            "Sub s = new Sub(); if (s.scoreFromSuper() != 31) throw new AssertionError(); s.change(); if (s.scoreFromSuper() != 33) throw new AssertionError();",
            clean(&[]),
            clean(&[]),
        ),
        (
            "protected_foreign_field",
            "KEPT = new FieldSub().other(new Entity());",
            clean(&["game/Entity#score:I"]),
            fails("VerifyError"),
        ),
        (
            "null_call",
            "Entity e = null; e.tick();",
            fails("NullPointerException"),
            fails("IllegalAccessError"),
        ),
        (
            "null_read",
            "Entity e = null; KEPT = e.score;",
            fails("NullPointerException"),
            fails("IllegalAccessError"),
        ),
        (
            "null_write",
            "Entity e = null; e.score = 6;",
            fails("NullPointerException"),
            fails("IllegalAccessError"),
        ),
        (
            "null_static_argument",
            "KEPT = Rules.registerInteger(null, 1);",
            clean(&[REGISTER]),
            fails("IllegalAccessError"),
        ),
        (
            "array_field",
            "KEPT = Rules.numbers;",
            Expect {
                counted: &["game/Rules#numbers:[I"],
                failed: Some("unknown value from counted host call game/Rules#numbers:[I was used"),
            },
            fails("IllegalAccessError"),
        ),
        (
            "store_payload",
            "KEPT = Rules.payload;",
            clean(&[PAYLOAD]),
            fails("IllegalAccessError"),
        ),
        (
            "inspect_payload",
            "KEPT = Rules.payload instanceof String;",
            used_payload("instanceof java/lang/String"),
            fails("IllegalAccessError"),
        ),
        (
            "inspect_injected",
            "KEPT = Rules.payload instanceof Extra;",
            used_payload("instanceof fixture/Extra"),
            fails("IllegalAccessError"),
        ),
        (
            "cast_injected",
            "KEPT = (Extra) Rules.payload;",
            used_payload("checkcast fixture/Extra"),
            fails("IllegalAccessError"),
        ),
        // Even an actual implementation still goes through the ordinary sandbox policy.
        (
            "guarded_policy",
            "java.util.random.RandomGenerator r = new Own(); KEPT = r.nextLong(1L, 3L);",
            clean(&["java/util/random/RandomGenerator#nextLong(JJ)J"]),
            clean(&["java/util/random/RandomGenerator#nextLong(JJ)J"]),
        ),
        (
            "reflect_instance_payload",
            "KEPT = Parent.class.isInstance(Rules.payload);",
            used_payload("java/lang/Class#isInstance"),
            fails("IllegalAccessError"),
        ),
        (
            "reflect_cast_payload",
            "KEPT = Parent.class.cast(Rules.payload);",
            used_payload("java/lang/Class#cast"),
            fails("IllegalAccessError"),
        ),
        (
            "missing_parent",
            "Object x = new Item(); KEPT = x instanceof Parent;",
            fails("class tweaker inject-interface fixture/Parent on game/Item"),
            clean(&[]),
        ),
        (
            "cast_parent",
            "Object x = new Item(); KEPT = (Parent) x;",
            fails("class tweaker inject-interface fixture/Parent on game/Item"),
            fails("ClassCastException"),
        ),
        (
            "call_parent",
            "Parent x = new Item(); KEPT = x.parent();",
            fails("class tweaker inject-interface fixture/Parent on game/Item"),
            fails("IncompatibleClassChangeError"),
        ),
        (
            "present_parent",
            "Object x = new Own(); if (!(x instanceof Parent) || ((Parent) x).parent() != 9 || new Object() instanceof Parent || (Parent) null != null) throw new AssertionError();",
            clean(&[]),
            clean(&[]),
        ),
        (
            "enum_lookup",
            "KEPT = Mode.valueOf(\"C\");",
            Expect {
                counted: &["game/Mode#valueOf(Ljava/lang/String;)Lgame/Mode;"],
                failed: Some("unknown value from counted host call game/Mode#valueOf"),
            },
            fails("IllegalArgumentException"),
        ),
        (
            "enum_reflection",
            "Class<?> c = Mode.class; KEPT = c.getEnumConstants().length;",
            fails("class tweaker extend-enum game/Mode"),
            clean(&[]),
        ),
        (
            "generic_enum_lookup",
            "KEPT = Enum.valueOf(Mode.class, \"C\");",
            fails("class tweaker extend-enum game/Mode"),
            fails("IllegalArgumentException"),
        ),
        (
            "other_enum",
            "if (String.class.getEnumConstants() != null || Thread.State.class.getEnumConstants().length == 0) throw new AssertionError();",
            clean(&[]),
            clean(&[]),
        ),
        // The owner is opened and the superclass gains an interface. Loading the
        // owner's class literal would fail before the receiver null check.
        (
            "opened_owner_null",
            "PackageItem p = null; try { p.getAsInt(); throw new AssertionError(); } catch (NullPointerException expected) {}",
            clean(&[]),
            fails("IllegalAccessError"),
        ),
        (
            "opened_owner_override",
            "PackageItem p = Item.packageItem(); KEPT = p.getAsInt();",
            clean(&["game/PackageItem#getAsInt()I"]),
            fails("IllegalAccessError"),
        ),
        // A method handle cannot be counted in place: the site refuses.
        (
            "handle",
            "Runnable r = new Entity()::tick; KEPT = r;",
            fails("class tweaker method game/Entity#tick()V"),
            fails("IllegalAccessError"),
        ),
    ]
}

#[test]
fn class_tweaker_sites_are_counted_or_refused() {
    let s = surface();
    let mut wrong = Vec::new();
    for (name, body, with, without) in scenarios() {
        for (tweaked, expect) in [(true, &with), (false, &without)] {
            let jar = mod_jar(
                s,
                name,
                body,
                tweaked.then(|| fixture().join("mod.classtweaker")),
            );
            let report = hotspot(s, &jar);
            assert_eq!(report["booted"], true, "{name}: {report}");
            let (counted, total) = counted_outside_the_bootstrap(&report);
            let failed = report["failed"].as_array().unwrap();
            let ok_counts = counted == expect.counted && total == expect.counted.len();
            let ok_failed = match expect.failed {
                None => failed.is_empty(),
                Some(text) => failed.len() == 1 && failed[0].as_str().unwrap().contains(text),
            };
            if !ok_counts || !ok_failed {
                wrong.push(format!(
                    "{name} (tweaker: {tweaked}): counted {counted:?} ({} calls), want {:?}; failed {}, want {:?}",
                    report["unknown_host_call_count"],
                    expect.counted,
                    report["failed"],
                    expect.failed
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

#[test]
fn bound_enum_suppliers_check_the_captured_class_only_when_invoked() {
    let s = surface();
    for (name, body, observes) in [
        (
            "other_supplier",
            r#"
            java.util.function.Supplier<Thread.State[]> get = Thread.State.class::getEnumConstants;
            var first = get.get();
            var second = get.get();
            if (first == second || first[0] != Thread.State.NEW || !java.util.Arrays.equals(second, Thread.State.values()))
                throw new AssertionError();
            first[0] = null;
            if (get.get()[0] != Thread.State.NEW) throw new AssertionError();"#,
            false,
        ),
        (
            "lazy_supplier",
            "java.util.function.Supplier<Mode[]> get = Mode.class::getEnumConstants; KEPT = get;",
            false,
        ),
        (
            "used_supplier",
            "java.util.function.Supplier<Mode[]> get = Mode.class::getEnumConstants; KEPT = get.get();",
            true,
        ),
    ] {
        for tweaked in [false, true] {
            let jar = mod_jar(
                s,
                name,
                body,
                tweaked.then(|| fixture().join("mod.classtweaker")),
            );
            let r = hotspot(s, &jar);
            let failed = r["failed"].as_array().unwrap();
            let refusals = r["bridge_refusals"].as_array().unwrap();
            if tweaked && observes {
                assert_eq!(failed.len(), 1, "{name}: {r}");
                assert_eq!(refusals.len(), 1, "{name}: {r}");
                assert!(
                    refusals[0]
                        .as_str()
                        .unwrap()
                        .contains("class tweaker extend-enum game/Mode"),
                    "{r}"
                );
            } else {
                let (outside, total) = counted_outside_the_bootstrap(&r);
                assert!(outside.is_empty() && total == 0, "{name}: {r}");
                assert!(failed.is_empty() && refusals.is_empty(), "{r}");
            }
        }
    }
}

#[test]
fn extension_queries_only_refuse_changed_answers() {
    let s = surface();
    let parent = "class tweaker inject-interface fixture/Parent on game/Item";
    let mode = "class tweaker extend-enum game/Mode";
    let mut wrong = Vec::new();
    for (name, body, reason) in [
        (
            "jdk_parent",
            r#"java.util.function.IntSupplier s = new Item();
            try { KEPT = s.getAsInt(); throw new AssertionError(); }
            catch (IncompatibleClassChangeError expected) { KEPT = -1; }"#,
            Some("class tweaker inject-interface java/util/function/IntSupplier on game/Item"),
        ),
        (
            "jdk_ancestor",
            r#"java.util.function.Function<Object, Object> f = new Item();
            try { KEPT = f.apply("x"); throw new AssertionError(); }
            catch (IncompatibleClassChangeError expected) { KEPT = -1; }"#,
            Some("class tweaker inject-interface java/util/function/Function on game/Item"),
        ),
        (
            "class_instance",
            "if (Parent.class.isInstance(new Item())) throw new AssertionError();",
            Some(parent),
        ),
        (
            "class_assign",
            "if (Parent.class.isAssignableFrom(Item.class)) throw new AssertionError();",
            Some(parent),
        ),
        (
            "class_cast",
            "try { KEPT = Parent.class.cast(new Item()); throw new AssertionError(); } catch (ClassCastException expected) {}",
            Some(parent),
        ),
        (
            "array_instance",
            "Object a = new Item[0]; if (a instanceof Parent[]) throw new AssertionError();",
            Some(parent),
        ),
        (
            "array_cast",
            "Object a = new Item[0][0]; try { KEPT = (Parent[][]) a; throw new AssertionError(); } catch (ClassCastException expected) {}",
            Some(parent),
        ),
        (
            "array_class_instance",
            "if (Parent[][].class.isInstance(new Item[0][0])) throw new AssertionError();",
            Some(parent),
        ),
        (
            "array_class_assign",
            "if (Parent[].class.isAssignableFrom(Item[].class)) throw new AssertionError();",
            Some(parent),
        ),
        (
            "array_class_cast",
            "try { KEPT = Parent[].class.cast(new Item[0]); throw new AssertionError(); } catch (ClassCastException expected) {}",
            Some(parent),
        ),
        (
            "ordinary_calls",
            r#"java.util.function.IntSupplier s = new Own();
            java.util.function.Function<Object,Object> f = new Own();
            java.util.function.LongBinaryOperator op = new Own();
            if (s.getAsInt() != 7 || f.apply(s) != s || op.applyAsLong(4L, 2L) != 42) throw new AssertionError();
            s = null;
            try { KEPT = s.getAsInt(); throw new AssertionError(); } catch (NullPointerException expected) {}"#,
            None,
        ),
        (
            "actual_impl",
            r#"class Real extends Item implements Extra {}
            Object x = new Real(); Object a = new Real[0];
            if (!Parent.class.isInstance(x) || Parent.class.cast(x) != x || !Parent.class.isAssignableFrom(Real.class)
                    || !(a instanceof Parent[]) || Parent[].class.cast(a) != a || !Parent[].class.isAssignableFrom(Real[].class)
                    || ((java.util.function.IntSupplier) x).getAsInt() != 7) throw new AssertionError();"#,
            None,
        ),
        (
            "unrelated_queries",
            r#"Object x = new Object(); Object a = new Object[]{new Item()};
            if (Parent.class.isInstance(x) || Parent.class.isAssignableFrom(Object.class) || a instanceof Parent[]
                    || Parent[].class.isInstance(a) || Parent.class.isInstance(null) || Parent.class.cast(null) != null
                    || Parent[].class.cast(null) != null) throw new AssertionError();
            try { KEPT = Parent.class.cast(x); throw new AssertionError(); } catch (ClassCastException expected) {}
            try { KEPT = Parent.class.isAssignableFrom(null); throw new AssertionError(); } catch (NullPointerException expected) {}
            Class<?> c = null;
            try { KEPT = c.isInstance(new Item()); throw new AssertionError(); } catch (NullPointerException expected) {}"#,
            None,
        ),
        (
            "dimensions",
            r#"Object a = new Item[0][0]; Object b = new Item[0]; Object p = new int[0];
            if (a instanceof Parent[] || b instanceof Parent[][] || p instanceof Parent[] || b instanceof Parent
                    || Parent[].class.isInstance(a) || Parent[][].class.isInstance(b) || Parent[].class.isInstance(p)
                    || Parent[].class.isAssignableFrom(Item[][].class) || Parent[][].class.isAssignableFrom(Item[].class)
                    || !Object[].class.isInstance(a)) throw new AssertionError();
            try { KEPT = Parent[][].class.cast(b); throw new AssertionError(); } catch (ClassCastException expected) {}"#,
            None,
        ),
        (
            "enum_field",
            r#"try { KEPT = Mode.class.getField("C"); throw new AssertionError(); } catch (NoSuchFieldException expected) {}"#,
            Some(mode),
        ),
        (
            "enum_declared",
            r#"try { KEPT = Mode.class.getDeclaredField("C"); throw new AssertionError(); } catch (NoSuchFieldException expected) {}"#,
            Some(mode),
        ),
        ("enum_fields", "KEPT = Mode.class.getFields();", Some(mode)),
        (
            "enum_declared_fields",
            "KEPT = Mode.class.getDeclaredFields();",
            Some(mode),
        ),
        (
            "enum_other_fields",
            r#"try { KEPT = Mode.class.getField("A"); KEPT = Mode.class.getDeclaredField("B"); }
            catch (NoSuchFieldException e) { throw new AssertionError(e); }
            try { KEPT = Mode.class.getField("D"); throw new AssertionError(); } catch (NoSuchFieldException expected) {}
            KEPT = String.class.getFields();"#,
            None,
        ),
    ] {
        for tweaked in [false, true] {
            let jar = mod_jar(
                s,
                name,
                body,
                tweaked.then(|| fixture().join("mod.classtweaker")),
            );
            let r = hotspot(s, &jar);
            let refusals = r["bridge_refusals"].as_array().unwrap();
            let failed = r["failed"].as_array().unwrap();
            let expected = reason.filter(|_| tweaked);
            let (outside, total) = counted_outside_the_bootstrap(&r);
            let ok = match expected {
                Some(text) => {
                    r["verdict"] == "refused"
                        && failed.len() == 1
                        && refusals.len() == 1
                        && refusals[0].as_str().unwrap().contains(text)
                }
                None => failed.is_empty() && refusals.is_empty(),
            };
            if !ok || r["booted"] != true || total != 0 || !outside.is_empty() {
                wrong.push(format!("{name} tweaked={tweaked} expected={expected:?} verdict={} count={total} refusals={refusals:?} failed={failed:?}",r["verdict"]));
            }
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

#[test]
fn inherited_tweaker_members() {
    let s = surface();
    let mut wrong = Vec::new();
    for (name, body, inherited) in [
        (
            "inherited_default",
            r#"try { KEPT = new Item().andThen(new Own()); }
            catch (NoSuchMethodError expected) { KEPT = -1; }"#,
            "count",
        ),
        (
            "existing_default",
            r#"if (!"kept".equals(new Own().andThen(new Own()).apply("kept"))) throw new AssertionError();"#,
            "clean",
        ),
        (
            "existing_on_subclass",
            r#"class Real extends Item implements java.util.function.Function<Object, Object> {
                public Object apply(Object value) { return value; }
            }
            if (!"kept".equals(new Real().andThen(new Own()).apply("kept"))) throw new AssertionError();"#,
            "clean",
        ),
        (
            "abstract_on_subclass",
            r#"class Real extends Item implements java.util.function.IntSupplier {}
            try { KEPT = new Real().getAsInt(); }
            catch (AbstractMethodError expected) { KEPT = -1; }"#,
            "implementation",
        ),
        (
            "overridden_on_subclass",
            r#"class Real extends Item implements java.util.function.Function<Object, Object> {
                public Object apply(Object value) { return value; }
            }
            KEPT = new Real().compose(new Own());"#,
            "override",
        ),
        (
            "changed_mod_default",
            r#"class Real extends Item implements Parent {}
            KEPT = new Real().inherited();"#,
            "mod_default",
        ),
        (
            "class_wins",
            r#"class Real extends Item implements java.util.function.IntSupplier {
                public int getAsInt() { return 4; }
            }
            if (new Real().getAsInt() != 4) throw new AssertionError();"#,
            "clean",
        ),
        (
            "virtual_override",
            r#"class Real extends Item implements java.util.function.IntSupplier {}
            class Child extends Real { public int getAsInt() { return 4; } }
            Real r = new Child();
            if (r.getAsInt() != 4) throw new AssertionError();"#,
            "clean",
        ),
        (
            "virtual_override_with_argument",
            r#"class Real extends Item implements java.util.function.Function<Object, Object> {
                public Object apply(Object value) { return value; }
            }
            class Middle extends Real {
                public <V> java.util.function.Function<V, Object> compose(
                        java.util.function.Function<? super V, ?> before) {
                    return v -> "child";
                }
            }
            class Child extends Middle {}
            Real r = new Child();
            if (!"child".equals(r.compose(new Own()).apply("ok"))) throw new AssertionError();"#,
            "clean",
        ),
        (
            "virtual_overload",
            r#"class Real extends Item implements java.util.function.IntSupplier {}
            class Child extends Real { public int getAsInt(int n) { return n; } }
            Real r = new Child();
            try { KEPT = r.getAsInt(); }
            catch (AbstractMethodError expected) { KEPT = -1; }"#,
            "implementation",
        ),
        (
            "virtual_null",
            r#"class Real extends Item implements java.util.function.IntSupplier {}
            Real r = null;
            try { r.getAsInt(); throw new AssertionError(); }
            catch (NullPointerException expected) {}"#,
            "clean",
        ),
        (
            "inherited_field",
            r#"try { KEPT = Mode.A.getClass().getField("C"); throw new AssertionError(); }
            catch (NoSuchFieldException expected) {}"#,
            "refuse",
        ),
        (
            "inherited_fields",
            "KEPT = Mode.A.getClass().getFields();",
            "refuse",
        ),
        (
            "hidden_fields",
            "KEPT = Mode.B.getClass().getFields();",
            "refuse",
        ),
        (
            "declared_only",
            r#"try { KEPT = Mode.A.getClass().getDeclaredField("C"); throw new AssertionError(); }
            catch (NoSuchFieldException expected) {}
            KEPT = Mode.A.getClass().getDeclaredFields();"#,
            "clean",
        ),
        (
            "hidden_field",
            r#"try {
                if (Mode.B.getClass().getField("C").getDeclaringClass() != Mode.B.getClass())
                    throw new AssertionError();
            } catch (NoSuchFieldException e) { throw new AssertionError(e); }"#,
            "clean",
        ),
    ] {
        for tweaked in [false, true] {
            let jar = mod_jar(
                s,
                name,
                body,
                tweaked.then(|| fixture().join("mod.classtweaker")),
            );
            let r = hotspot(s, &jar);
            let expected = if tweaked { inherited } else { "clean" };
            let failures = r["failed"].as_array().unwrap();
            let refusals = r["bridge_refusals"].as_array().unwrap();
            let (outside, total) = counted_outside_the_bootstrap(&r);
            let ok = match expected {
                "count" | "implementation" | "override" | "mod_default" => {
                    let key = match expected {
                        "mod_default" => "fixture/Mod$1Real#inherited()I",
                        "implementation" => "fixture/Mod$1Real#getAsInt()I",
                        "override" => {
                            "fixture/Mod$1Real#compose(Ljava/util/function/Function;)Ljava/util/function/Function;"
                        }
                        _ => {
                            "game/Item#andThen(Ljava/util/function/Function;)Ljava/util/function/Function;"
                        }
                    };
                    outside == [key] && total == 1 && failures.is_empty() && refusals.is_empty()
                }
                "refuse" => {
                    r["verdict"] == "refused"
                        && failures.len() == 1
                        && refusals.len() == 1
                        && refusals[0]
                            .as_str()
                            .unwrap()
                            .contains("class tweaker extend-enum game/Mode")
                        && total == 0
                        && outside.is_empty()
                }
                _ => failures.is_empty() && refusals.is_empty() && total == 0 && outside.is_empty(),
            };
            eprintln!(
                "{name} tweaked={tweaked} expected={expected} verdict={} counts={:?} failed={failures:?} refusals={refusals:?}",
                r["verdict"],
                counts(&r)
            );
            if !ok || r["booted"] != true {
                wrong.push(format!(
                    "{name} tweaked={tweaked} expected={expected} got {}",
                    r["verdict"]
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

#[test]
fn pinned_fabric_reader_checks_versions_and_implicit_owners() {
    let s = surface();
    run(Command::new("java")
        .arg("-cp")
        .arg(format!(
            "{}:{}",
            std::env::var("DECAF_FABRIC_RESOLVER_CP").unwrap(),
            s.dir.join("api").display()
        ))
        .arg(fixture().join("Reader.java"))
        .arg(fixture().join("mod.classtweaker"))
        .arg(s.dir.join("game/game/Mode.class"))
        .arg(s.dir.join("game/game/Item.class")));
}

#[test]
fn member_rows_open_the_owner_except_for_mutable() {
    let s = surface();
    for (name, text, expected) in [
        (
            "ctor_only",
            "accessWidener v1 official\n ACCESSIBLE method game/Secret <init> ()V # v1 trims comments",
            &[PEEK][..],
        ),
        (
            "field_only",
            "accessWidener v2 official\ntransitive-ACCESSIBLE field game/Secret hidden I",
            &[PEEK],
        ),
        (
            "mutable_only",
            "accessWidener v2 official\nmutable field game/Secret FLAG I",
            &[],
        ),
    ] {
        let file = write(&s.dir.join(format!("{name}.classtweaker")), text);
        let jar = mod_jar(
            s,
            name,
            "try { KEPT = Secret.peek(); } catch (IllegalAccessError e) { KEPT = e; }",
            Some(file),
        );
        let report = hotspot(s, &jar);
        assert_eq!(report["failed"], serde_json::json!([]), "{report}");
        assert_eq!(counts(&report), expected, "{report}");
        assert_eq!(report["unknown_host_call_count"], expected.len());
    }
    let file = write(
        &s.dir.join("method.classtweaker"),
        "classTweaker v1 official\nextendable method game/Sealed mark ()I",
    );
    let jar = mod_jar(s, "method_only", "KEPT = new Open();", Some(file));
    let report = hotspot(s, &jar);
    assert!(
        report["failed"][0]
            .as_str()
            .unwrap()
            .contains("extends final game/Sealed, which only a class tweaker makes extendable"),
        "{report}"
    );
    assert_eq!(report["unknown_host_call_count"], 0);
}

#[test]
fn an_already_open_surface_needs_no_tweaker_counts() {
    let s = surface();
    let jar = mod_jar(
        s,
        "preapplied",
        r#"try { KEPT = Mode.class.getField("C"); KEPT = Mode.class.getDeclaredField("C"); }
            catch (NoSuchFieldException e) { throw new AssertionError(e); }
            KEPT = Mode.class.getFields(); KEPT = Mode.class.getDeclaredFields();
            if (Secret.peek() != 3 || Secret.FLAG != 12 || Mode.values().length != 3
            || Mode.valueOf("C") != Mode.C || Mode.class.getEnumConstants().length != 3
            || Enum.valueOf(Mode.class, "C") != Mode.C || Mode.values(7) != 7) throw new AssertionError();"#,
        Some(fixture().join("mod.classtweaker")),
    );
    let report = run_report(command_with_cp(s, &jar, "opened:runtime:shims/shims.jar"));
    assert_eq!(report["failed"], serde_json::json!([]), "{report}");
    assert_eq!(report["bridge_refusals"], serde_json::json!([]), "{report}");
    let (outside, total) = counted_outside_the_bootstrap(&report);
    assert!(outside.is_empty() && total == 0, "{report}");
}

#[test]
fn an_overload_does_not_observe_enum_extension() {
    let s = surface();
    let jar = mod_jar(
        s,
        "overload",
        "if (Mode.values(7) != 7) throw new AssertionError();",
        Some(fixture().join("mod.classtweaker")),
    );
    let report = run_report(command_with_cp(s, &jar, "game:runtime:shims/shims.jar"));
    assert_eq!(report["failed"], serde_json::json!([]), "{report}");
    assert_eq!(report["bridge_refusals"], serde_json::json!([]), "{report}");
    let (outside, total) = counted_outside_the_bootstrap(&report);
    assert!(outside.is_empty() && total == 0, "{report}");
}

#[test]
fn catching_the_injection_refusal_still_affects_the_verdict() {
    let s = surface();
    let jar = mod_jar(
        s,
        "caught_guard",
        "try { KEPT = (Object) new Item() instanceof Extra; } catch (Error e) { KEPT = e; }",
        Some(fixture().join("mod.classtweaker")),
    );
    let report = hotspot(s, &jar);
    assert_eq!(report["booted"], true);
    let (outside, total) = counted_outside_the_bootstrap(&report);
    assert!(outside.is_empty() && total == 0, "{report}");
    assert_eq!(
        report["bridge_refusals"].as_array().unwrap().len(),
        1,
        "{report}"
    );
    assert!(
        report["bridge_refusals"][0]
            .as_str()
            .unwrap()
            .contains("class tweaker inject-interface fixture/Extra on game/Item")
    );
    // Entrypoints checks the stage's refusal log even after the mod catches the Error.
    assert_eq!(report["failed"].as_array().unwrap().len(), 1);
    assert_eq!(report["verdict"], "refused", "{report}");
}

#[test]
fn same_filename_in_another_mod_is_merged_and_diagnosed_by_id() {
    let s = surface();
    let main = mod_jar(
        s,
        "consumer",
        "try { KEPT = Secret.FLAG; } catch (IllegalAccessError e) { KEPT = e; }",
        Some(write(
            &s.dir.join("empty.classtweaker"),
            "accessWidener v1 official",
        )),
    );
    let dir = s.dir.join("provider");
    write(
        &dir.join("fabric.mod.json"),
        r#"{"schemaVersion":1,"id":"row-provider","version":"1","accessWidener":"mod.classtweaker"}"#,
    );
    let provider = s.dir.join("second.jar");
    for row in [
        None,
        Some("accessible class game.Secret"),
        Some("accessible class game/Secret"),
    ] {
        if let Some(row) = row {
            write(
                &dir.join("mod.classtweaker"),
                &format!("classTweaker v2 official\n# second mod\n{row}"),
            );
        }
        run(Command::new("jar")
            .arg("cf")
            .arg(&provider)
            .arg("-C")
            .arg(&dir)
            .arg("."));
        let mut cmd = command(s, &main);
        cmd.arg(&provider);
        if row == Some("accessible class game/Secret") {
            let report = run_report(cmd);
            assert_eq!(counts(&report), ["game/Secret#FLAG:I"], "{report}");
            assert_eq!(report["unknown_host_call_count"], 1);
            assert_eq!(report["failed"], serde_json::json!([]));
        } else {
            let out = cmd.output().unwrap();
            let error = String::from_utf8_lossy(&out.stdout);
            assert!(
                !out.status.success()
                    && error.contains("row-provider")
                    && error.contains("mod.classtweaker"),
                "{error}"
            );
            assert!(
                error.contains(if row.is_some() {
                    "mod.classtweaker:3"
                } else {
                    "Missing classTweaker file"
                }),
                "{error}"
            );
        }
    }
}

/// Knot refuses to launch a pack with a tweaker it cannot read; so does Decaf, by name.
#[test]
fn an_unreadable_class_tweaker_is_refused() {
    let s = surface();
    let old = fs::read_to_string(fixture().join("mod.classtweaker"))
        .unwrap()
        .replacen("v2", "v1", 1);
    for (text, line, want) in [
        (old.as_str(), 12, "Unknown access type: extend-enum"),
        (
            "accessWidener v1 official\ntransitive-accessible class game/Rules",
            2,
            "Unknown access type: transitive-accessible",
        ),
        (
            "accessWidener v2 official\ninject-interface game/Item fixture/Extra",
            2,
            "Unknown access type: inject-interface",
        ),
        (
            "classTweaker v2 official\nextend-enum game/Mode C extra",
            2,
            "Malformed class tweaker line",
        ),
        (
            "classTweaker v2 official\n accessible class game/Rules",
            2,
            "Leading whitespace",
        ),
        (
            "classTweaker v2 official\naccessible class game.Rules",
            2,
            "Class-names",
        ),
        (
            " classTweaker v2 official",
            1,
            "Invalid access widener file header",
        ),
        (
            "accessWidener v2 named\naccessible method game/Rules hidden ()I\n",
            1,
            "Namespace (named) does not match current runtime namespace (official)",
        ),
        (
            "accessWidener v3 official\n",
            1,
            "Invalid access widener file header",
        ),
        (
            "classTweaker v1 official\nmutable method game/Rules hidden ()I\n",
            2,
            "Malformed class tweaker line",
        ),
        (
            "classTweaker v1 official\nwidenable class game/Rules\n",
            2,
            "Unknown access type: widenable",
        ),
    ] {
        let file = s.dir.join("bad.classtweaker");
        fs::write(&file, text).unwrap();
        let jar = mod_jar(
            s,
            "unreadable_mod",
            "throw new AssertionError(\"entrypoint ran\");",
            Some(file),
        );
        let (status, output) = hotspot_raw(s, &jar);
        assert!(
            !status.success()
                && output.contains(want)
                && output.contains("unreadable-mod")
                && output.contains(&format!("mod.classtweaker:{line}"))
                && !output.contains("entrypoint ran"),
            "{text:?} (exit {status}): want {want:?} in\n{output}"
        );
    }
}

/// The runtime, a full shim surface with vanilla access, and the widened compile-time API.
fn build_surface(work: &Path) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut sources: Vec<PathBuf> = walk(&root.join("java/decaf/rt"))
        .into_iter()
        .filter(|p| {
            let text = p.to_string_lossy();
            text.ends_with(".java")
                && !text.contains("/fixtures/")
                && !text.contains("/mixin/impl/")
                && !text.contains("/logging/impl/")
        })
        .collect();
    sources.extend(
        fs::read_dir(root.join("tools/shimgen"))
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().is_some_and(|e| e == "java")),
    );
    run(Command::new("javac")
        .args(["--release", "25", "-d"])
        .arg(work.join("runtime"))
        .args(&sources));
    run(Command::new("javac")
        .args(["--release", "25", "-d"])
        .arg(work.join("game"))
        .args(walk(&fixture().join("game"))));
    run(Command::new("jar")
        .current_dir(work)
        .args(["cf", "game.jar", "-C", "game", "."]));
    fs::create_dir(work.join("shims")).unwrap();
    run(Command::new("java").current_dir(work).args([
        "-cp",
        "runtime",
        "decaf.rt.ShimGen",
        "--full",
        "shims",
        "game.jar",
    ]));
    // Preserve Entity.tick() and the Item factory so the fixture methods do
    // not add their own counts. Preserve PackageItem's original visibility and
    // ConcreteItem's override. Field and enum probes still use generated classes.
    fs::create_dir_all(work.join("runtime/game")).unwrap();
    for name in ["Entity", "Item", "PackageItem", "ConcreteItem"] {
        let file = format!("game/{name}.class");
        fs::copy(
            work.join("game").join(&file),
            work.join("runtime").join(&file),
        )
        .unwrap();
    }
    run(Command::new("javac")
        .args(["--release", "25", "-d"])
        .arg(work.join("api"))
        .args(walk(&fixture().join("api"))));
    fs::create_dir_all(work.join("opened/game")).unwrap();
    for name in ["Secret", "Mode"] {
        let file = format!("game/{name}.class");
        fs::copy(
            work.join("api").join(&file),
            work.join("opened").join(&file),
        )
        .unwrap();
    }
}

/// A Fabric jar whose `main` entrypoint `fixture.Mod` runs `body`, with `tweaker` as its
/// `accessWidener` when given.
fn mod_jar(s: &Surface, name: &str, body: &str, tweaker: Option<PathBuf>) -> PathBuf {
    let dir = s.dir.join(format!(
        "{name}-{}",
        if tweaker.is_some() {
            "tweaked"
        } else {
            "plain"
        }
    ));
    let _ = fs::remove_dir_all(&dir);
    let classes = dir.join("classes");
    fs::create_dir_all(&classes).unwrap();
    let widener = match &tweaker {
        Some(file) => {
            fs::copy(file, classes.join("mod.classtweaker")).unwrap();
            r#","accessWidener":"mod.classtweaker""#
        }
        None => "",
    };
    fs::write(
        classes.join("fabric.mod.json"),
        format!(
            r#"{{"schemaVersion":1,"id":"{}","version":"1","entrypoints":{{"main":["fixture.Mod"]}}{widener}}}"#,
            name.replace('_', "-")
        ),
    )
    .unwrap();
    let src = dir.join("src/fixture");
    let mut files = vec![write(
        &src.join("Mod.java"),
        &format!(
            r#"package fixture;
import game.*;
public class Mod {{
    static Object KEPT;
    public void onInitialize() {{ {body} }}
}}"#
        ),
    )];
    for (file, text) in [
        (
            // The verifier checks the whole class, even when only own() or sup() is called.
            "OtherSub.java",
            "package fixture; public class OtherSub extends game.Entity { void other(game.Entity e) { e.tick(); } }",
        ),
        (
            "Sub.java",
            r#"package fixture;
public class Sub extends game.Entity {
    void own() { tick(); }
    void sup() { super.tick(); }
    int scoreFromSuper() { return super.score; }
    void change() { super.score = 33; }
}"#,
        ),
        (
            "FieldSub.java",
            "package fixture; public class FieldSub extends game.Entity { int other(game.Entity e) { return e.score; } }",
        ),
        (
            "Aged.java",
            "package fixture;\npublic class Aged extends game.Entity { public int age() { return 1; } }",
        ),
        (
            "Open.java",
            "package fixture;\npublic class Open extends game.Sealed {}",
        ),
        (
            "Own.java",
            "package fixture;\npublic class Own implements Extra {}",
        ),
    ] {
        files.push(write(&src.join(file), text));
    }
    files.extend(walk(&fixture().join("api/fixture")));
    run(Command::new("javac")
        .args(["--release", "25", "-cp"])
        .arg(s.dir.join("api"))
        .arg("-d")
        .arg(&classes)
        .args(&files));
    let jar = dir.join(format!("{name}.jar"));
    run(Command::new("jar")
        .arg("cf")
        .arg(&jar)
        .arg("-C")
        .arg(&classes)
        .arg("."));
    jar
}

fn command(s: &Surface, jar: &Path) -> Command {
    command_with_cp(s, jar, "runtime:shims/shims.jar")
}

fn command_with_cp(s: &Surface, jar: &Path, cp: &str) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_decaf-hotspot"));
    command
        .current_dir(&s.dir)
        .args(["run", "--kind", "main", "--facts"])
        .arg("shims/facts.txt")
        .args(["--cp", cp])
        .env("DECAF_JVM_OPTS", "-Ddecaf.rewrite.cache=off")
        .arg(jar);
    command
}

/// `decaf-hotspot run`'s report for the jar's `main` entrypoints.
fn hotspot(s: &Surface, jar: &Path) -> Value {
    run_report(command(s, jar))
}

fn run_report(mut command: Command) -> Value {
    let output = command.output().unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let report: Value = stdout
        .lines()
        .rev()
        .find_map(|line| serde_json::from_str(line).ok())
        .unwrap_or_else(|| {
            panic!(
                "{command:?}: {stdout}\n{}",
                String::from_utf8_lossy(&output.stderr)
            )
        });
    assert!(output.status.success(), "{command:?}: {report}");
    report
}

/// The run's exit status and everything it printed, for a launch that may not report.
fn hotspot_raw(s: &Surface, jar: &Path) -> (std::process::ExitStatus, String) {
    let output = command(s, jar).output().unwrap();
    (
        output.status,
        format!(
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        ),
    )
}

fn counts(report: &Value) -> Vec<String> {
    let mut out: Vec<String> = report["unknown_host_calls"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row[0].as_str().unwrap().to_owned())
        .collect();
    out.sort();
    out
}

/// `counts` and their total without what `inject-interface` / `extend-enum` add to classes of
/// unknown bootstrap place (docs/hotspot/mixin.md, "Mods' code inside the game's bootstrap").
fn counted_outside_the_bootstrap(report: &Value) -> (Vec<String>, usize) {
    let members: Vec<&str> = report["bootstrap_callbacks"]["callbacks"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| row["target"].as_str())
        .collect();
    let mut out = Vec::new();
    let mut total = 0usize;
    for row in report["unknown_host_calls"].as_array().unwrap() {
        let key = row[0].as_str().unwrap();
        if members.contains(&key) {
            continue;
        }
        out.push(key.to_owned());
        total += row[1].as_u64().unwrap() as usize;
    }
    out.sort();
    (out, total)
}

fn write(path: &Path, text: &str) -> PathBuf {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
    path.to_path_buf()
}

fn run(command: &mut Command) {
    let output = command.output().unwrap();
    assert!(
        output.status.success(),
        "{command:?}: {}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files.extend(walk(&path));
        } else {
            files.push(path);
        }
    }
    files
}

#[test]
fn tweaker_loader_lifetime_and_cache_context() {
    let s = surface();
    // These exact lines (no comments) are also the reader's digest input.
    let rows = write(
        &s.dir.join("lifetime.classtweaker"),
        "classTweaker v2 official\naccessible method game/Entity tick ()V\naccessible method game/Rules registerInteger (Ljava/lang/String;I)I\ninject-interface game/Item fixture/Extra\nextendable class net/minecraft/fixture/Locked\nextendable method net/minecraft/fixture/Steps step ()I\naccessible class net/minecraft/fixture/Callbacks$Callback\n",
    );
    let body =
        r#"KEPT = Rules.registerInteger("x", 3); KEPT = (Object) new Item() instanceof Parent;"#;
    let tweaked = mod_jar(s, "lifetime", body, Some(rows.clone()));
    let bare = mod_jar(s, "lifetime", body, None);
    run(Command::new("javac")
        .current_dir(&s.dir)
        .args(["--release", "25", "-cp", "runtime", "-d", "probe"])
        .arg(fixture().join("LoaderProbe.java")));
    run(Command::new("java")
        .current_dir(&s.dir)
        .args([
            "-Ddecaf.rewrite.cache=loader-cache",
            "-cp",
            "probe:runtime:shims/shims.jar",
            "decaf.rt.LoaderProbe",
        ])
        .arg(tweaked)
        .arg(bare)
        .arg(rows));
    run(Command::new("java").current_dir(&s.dir).args([
        "-cp",
        "probe:runtime:shims/shims.jar",
        "decaf.rt.LoaderProbe",
        "reserved",
    ]));
}

/// A host call that looks up a shim holds the bridge state, and a mod thread that defines a class
/// holds the loader's monitor and wants that state. The lookup must not wait for the monitor.
#[test]
fn a_shim_lookup_never_waits_for_the_loader_that_defines_mod_classes() {
    let s = surface();
    let jar = mod_jar(s, "locks", "KEPT = null;", None);
    run(Command::new("javac")
        .current_dir(&s.dir)
        .args(["--release", "25", "-cp", "runtime", "-d", "locks-probe"])
        .arg(fixture().join("LoaderLocks.java")));
    run(Command::new("java")
        .current_dir(&s.dir)
        .args([
            "-cp",
            "locks-probe:runtime:shims/shims.jar",
            "decaf.rt.LoaderLocks",
        ])
        .arg(jar));
}

/// The parent must define the actual widened classes. A method reference to the
/// private static bridge, unlike an ordinary invocation, cannot use a counted site.
/// Keep the caller and rewrite cache across launches while changing just the provider.
#[test]
fn selected_game_access_is_exact_and_private_to_one_launch() {
    let s = surface();
    let caller = mod_jar(
        s,
        "game_access",
        r#"
        if ((net.minecraft.resources.Identifier.class.getModifiers() & 16) == 0)
            throw new AssertionError("changed an audited exact carrier");
        class Child extends net.minecraft.fixture.Locked {
            @Override public int open() { return 2; }
        }
        class Derived extends net.minecraft.fixture.Steps {
            @Override public int step() { return 17; }
        }
        if (Child.class.getSuperclass() != net.minecraft.fixture.Locked.class ||
            Derived.class.getSuperclass() != net.minecraft.fixture.Steps.class)
            throw new AssertionError("split shim identity");
        net.minecraft.fixture.Callbacks.Callback cb = () -> 17;
        if (cb.run() != 17 || (net.minecraft.fixture.Callbacks.Callback.class.getModifiers() & 1) == 0)
            throw new AssertionError("callback not open");
        java.util.function.Consumer<net.minecraft.fixture.Callbacks.Callback> send =
            net.minecraft.fixture.Callbacks::submit;
        send.accept(cb);
        try {
            net.minecraft.fixture.Callbacks.submit(cb, 0);
            throw new AssertionError("opened another overload");
        } catch (IllegalAccessError expected) {}
        "#,
        None,
    );
    let dir = s.dir.join("game-grant");
    let provider = dir.join("provider.jar");
    let classes = dir.join("classes");
    write(
        &classes.join("fabric.mod.json"),
        r#"{"schemaVersion":1,"id":"game-grant","version":"1","accessWidener":"game.ct"}"#,
    );
    let class = "extendable class net/minecraft/fixture/Locked";
    let method = "extendable method net/minecraft/fixture/Steps step ()I";
    let callback = "accessible class net/minecraft/fixture/Callbacks$Callback";
    let submit = "accessible method net/minecraft/fixture/Callbacks submit (Lnet/minecraft/fixture/Callbacks$Callback;)V";
    let grant = |rows: &[&str]| {
        write(
            &classes.join("game.ct"),
            &format!("classTweaker v2 official\n{}\n", rows.join("\n")),
        );
        run(Command::new("jar")
            .arg("cf")
            .arg(&provider)
            .arg("-C")
            .arg(&classes)
            .arg("."));
    };
    let execute = |cp: &str, with_grant: bool| {
        let mut cmd = command_with_cp(s, &caller, cp);
        cmd.env_remove("DECAF_ARCHIVE_MODE")
            .env("DECAF_JVM_OPTS", "-Ddecaf.rewrite.cache=game-grant/cache");
        if with_grant {
            cmd.arg(&provider);
        }
        run_report(cmd)
    };
    let cp = "runtime:shims/shims.jar";
    let check = |report: &Value, expected: &str| {
        assert_eq!(report["failed"].as_array().unwrap().len(), 1, "{report}");
        assert!(
            report["failed"][0].as_str().unwrap().contains(expected),
            "{report}"
        );
    };
    let original = fs::read(s.dir.join("shims/shims.jar")).unwrap();
    grant(&[
        class,
        method,
        callback,
        submit,
        "extendable class net/minecraft/resources/Identifier",
    ]);
    for warm in [false, true] {
        let report = execute(cp, true);
        assert_eq!(report["failed"], serde_json::json!([]), "{report}");
        assert_eq!(
            report["scale"]["rewrite_cache_hits"].as_u64().unwrap() > 0,
            warm,
            "{report}"
        );
        assert_eq!(
            counts(&report),
            ["net/minecraft/fixture/Callbacks#submit(Lnet/minecraft/fixture/Callbacks$Callback;)V"],
            "{report}"
        );
        assert_eq!(report["unknown_host_call_count"], 1, "{report}");
        check(&execute(cp, false), "final class");
    }
    // A class with the right binary name but served before the indexed
    // shim jar is ineligible. The existing definition guard still fires.
    check(
        &execute("game:runtime:shims/shims.jar", true),
        "extends final net/minecraft/fixture/Locked",
    );
    // The callback type can appear only in a lambda site's result. An
    // ineligible parent class must still cause a recorded refusal there.
    let lambda = mod_jar(
        s,
        "game_callback_shadow",
        r#"
        try {
            net.minecraft.fixture.Callbacks.Callback f = () -> 9;
            KEPT = f;
        } catch (IllegalAccessError swallowed) {}
        "#,
        None,
    );
    let mut cmd = command_with_cp(s, &lambda, "game:runtime:shims/shims.jar");
    cmd.env_remove("DECAF_ARCHIVE_MODE").arg(&provider);
    let shadow = run_report(cmd);
    assert_eq!(shadow["verdict"], "refused", "{shadow}");
    assert_eq!(shadow["failed"].as_array().unwrap().len(), 1, "{shadow}");
    assert_eq!(
        shadow["bridge_refusals"].as_array().unwrap().len(),
        1,
        "{shadow}"
    );
    assert!(
        shadow["bridge_refusals"][0]
            .as_str()
            .unwrap()
            .contains("class tweaker accessible class net/minecraft/fixture/Callbacks$Callback"),
        "{shadow}"
    );
    assert_eq!(shadow["unknown_host_call_count"], 0, "{shadow}");
    // A real, already non-final method also opens its final class. A
    // nonexistent descriptor never qualifies for that authority.
    grant(&[
        "extendable method net/minecraft/fixture/Locked open ()I",
        method,
        callback,
        submit,
    ]);
    let implicit = execute(cp, true);
    assert_eq!(implicit["failed"], serde_json::json!([]), "{implicit}");
    assert_eq!(implicit["unknown_host_call_count"], 1, "{implicit}");
    grant(&[
        "extendable method net/minecraft/fixture/Locked open (I)I",
        method,
        callback,
        submit,
    ]);
    check(
        &execute(cp, true),
        "extends final net/minecraft/fixture/Locked",
    );
    // This row would collide with open()I if the name and descriptor
    // were trusted as a single concatenated string.
    grant(&[
        "extendable method net/minecraft/fixture/Locked open( )I",
        method,
        callback,
        submit,
    ]);
    check(
        &execute(cp, true),
        "extends final net/minecraft/fixture/Locked",
    );
    grant(&[
        class,
        "extendable method net/minecraft/fixture/Steps step (I)I",
        callback,
        submit,
    ]);
    let wrong_overload = execute(cp, true);
    check(&wrong_overload, "overrides final");
    assert_eq!(
        wrong_overload["bridge_refusals"],
        serde_json::json!([]),
        "{wrong_overload}"
    );
    grant(&[class, method, callback]);
    check(&execute(cp, true), "IllegalAccessError");
    grant(&[class, method, submit]);
    check(&execute(cp, true), "IllegalAccessError");
    let constructor = mod_jar(
        s,
        "game_ctor",
        r#"
        KEPT = new net.minecraft.fixture.Callbacks(() -> {});
        try {
            KEPT = new net.minecraft.fixture.Callbacks(3);
            throw new AssertionError("opened another constructor");
        } catch (IllegalAccessError expected) {}
        "#,
        None,
    );
    let construct = |target: &Path| {
        let mut cmd = command_with_cp(s, target, cp);
        cmd.env_remove("DECAF_ARCHIVE_MODE").arg(&provider);
        run_report(cmd)
    };
    check(&construct(&constructor), "IllegalAccessError");
    grant(&[
        "accessible method net/minecraft/fixture/Callbacks <init> (Lnet/minecraft/fixture/Callbacks$Factory;)V",
    ]);
    let report = construct(&constructor);
    assert_eq!(report["failed"], serde_json::json!([]), "{report}");
    assert_eq!(
        counts(&report),
        ["net/minecraft/fixture/Callbacks#<init>(Lnet/minecraft/fixture/Callbacks$Factory;)V"],
        "{report}"
    );
    assert_eq!(report["unknown_host_call_count"], 1, "{report}");

    // A subclass can invoke the generated constructor. A subsequent write
    // to a still-private final field needs its own access and mutability
    // grants and stays counted with the symbolic field owner.
    let inherited = mod_jar(
        s,
        "game_ctor_sub",
        r#"
        class SubCallbacks extends net.minecraft.fixture.Callbacks {
            SubCallbacks() {
                super(() -> {});
                factory = () -> {};
            }
        }
        KEPT = new SubCallbacks();
        "#,
        None,
    );
    grant(&[
        "accessible method net/minecraft/fixture/Callbacks <init> (Lnet/minecraft/fixture/Callbacks$Factory;)V",
        "accessible field net/minecraft/fixture/Callbacks factory Lnet/minecraft/fixture/Callbacks$Factory;",
        "mutable field net/minecraft/fixture/Callbacks factory Lnet/minecraft/fixture/Callbacks$Factory;",
    ]);
    let report = construct(&inherited);
    assert_eq!(report["failed"], serde_json::json!([]), "{report}");
    assert_eq!(
        counts(&report),
        [
            "fixture/Mod$1SubCallbacks#factory:Lnet/minecraft/fixture/Callbacks$Factory;",
            "net/minecraft/fixture/Callbacks#<init>(Lnet/minecraft/fixture/Callbacks$Factory;)V",
        ],
        "{report}"
    );
    assert_eq!(report["unknown_host_call_count"], 2, "{report}");

    // An unsupported constructor still takes the existing refusal path,
    // even with an exact accessible grant on the same indexed owner.
    let other_constructor = mod_jar(
        s,
        "game_ctor_other",
        "KEPT = new net.minecraft.fixture.Callbacks(3);",
        None,
    );
    grant(&["accessible method net/minecraft/fixture/Callbacks <init> (I)V"]);
    check(
        &construct(&other_constructor),
        "class tweaker method net/minecraft/fixture/Callbacks#<init>(I)V",
    );
    // This root still appears on the command line but Fabric excludes it
    // on the server. Its grants must never reach the launch surface.
    write(
        &classes.join("fabric.mod.json"),
        r#"{"schemaVersion":1,"id":"game-grant","version":"1","environment":"client","accessWidener":"game.ct"}"#,
    );
    grant(&[class, method, callback, submit]);
    let excluded = execute(cp, true);
    check(&excluded, "final class");
    assert_eq!(
        excluded["bridge_refusals"],
        serde_json::json!([]),
        "{excluded}"
    );
    assert_eq!(fs::read(s.dir.join("shims/shims.jar")).unwrap(), original);
}

/// A selected grant opens a generated subclass's exact boolean constructor.
/// An unrelated overload and a shim inheriting a default stay closed.
#[test]
fn protected_boolean_constructor_keeps_its_route() {
    let s = surface();
    let body = r#"
        java.util.function.Supplier<net.minecraft.fixture.Flag> supplier =
            () -> new net.minecraft.fixture.Flag(false);
        var first = supplier.get();
        if (first.getClass() != net.minecraft.fixture.Flag.class || first == supplier.get())
            throw new AssertionError("wrong constructor identity");
        KEPT = first;
        try {
            KEPT = new net.minecraft.fixture.Flag(0);
            throw new AssertionError("opened another constructor");
        } catch (IllegalAccessError expected) {}
    "#;
    let launch = |jar: &Path, cp: &str| {
        let mut cmd = command_with_cp(s, jar, cp);
        cmd.env_remove("DECAF_ARCHIVE_MODE");
        run_report(cmd)
    };
    let cp = "runtime:shims/shims.jar";
    let grant = write(
        &s.dir.join("flag.ct"),
        "classTweaker v2 official\naccessible method net/minecraft/fixture/Flag <init> (Z)V\n",
    );
    let caller = mod_jar(s, "flag_ctor", body, Some(grant));
    let report = launch(&caller, cp);
    assert_eq!(report["failed"], serde_json::json!([]), "{report}");
    assert_eq!(report["bridge_refusals"], serde_json::json!([]), "{report}");
    assert_eq!(
        report["unknown_host_calls"],
        serde_json::json!([["net/minecraft/fixture/Flag#<init>(Z)V", 2]]),
        "{report}"
    );
    assert_eq!(report["unknown_host_call_count"], 2, "{report}");

    let bare = mod_jar(s, "flag_ctor", body, None);
    let denied = launch(&bare, cp);
    assert!(
        denied["failed"][0]
            .as_str()
            .unwrap()
            .contains("IllegalAccessError"),
        "{denied}"
    );
    assert_eq!(denied["unknown_host_call_count"], 0, "{denied}");

    let defaults = mod_jar(
        s,
        "flag_default",
        "KEPT = new net.minecraft.fixture.DefaultFlag(false);",
        Some(write(
            &s.dir.join("flag_default.ct"),
            "classTweaker v2 official\naccessible method net/minecraft/fixture/DefaultFlag <init> (Z)V\n",
        )),
    );
    for (report, name) in [
        (launch(&caller, "game:runtime:shims/shims.jar"), "Flag"),
        (launch(&defaults, cp), "DefaultFlag"),
    ] {
        let reason = format!("class tweaker method net/minecraft/fixture/{name}#<init>(Z)V");
        assert!(
            report["failed"][0].as_str().unwrap().contains(&reason),
            "{report}"
        );
        assert_eq!(report["verdict"], "refused", "{report}");
        assert_eq!(report["unknown_host_call_count"], 0, "{report}");
    }
}

/// VillagersPlus's `PoiTypes.getBlockStates` row makes that one private static method public on
/// the launch surface, so its calls enter the bridge's route. A method reference shows it: a
/// site the planner counts cannot be a handle, and refuses. Its overload, its neighbour and the
/// same method of another class keep the planner's answer with a row of their own.
#[test]
fn poi_block_states_open_alone_on_the_launch_surface() {
    const POI: &str = "net/minecraft/world/entity/ai/village/poi/PoiTypes";
    const OTHER: &str = "net/minecraft/fixture/OtherPoiTypes";
    const DESC: &str = "(Lnet/minecraft/world/level/block/Block;)Ljava/util/Set;";
    const OVERLOAD: &str = "(Lnet/minecraft/world/level/block/Block;I)Ljava/util/Set;";
    let s = surface();
    let cp = "runtime:shims/shims.jar";
    let launch = |name: &str, body: &str, row: Option<(&str, &str, &str)>, cp: &str| {
        let tweaker = row.map(|(owner, method, desc)| {
            write(
                &s.dir.join(format!("{name}.ct")),
                &format!("accessWidener v2 official\naccessible method {owner} {method} {desc}\n"),
            )
        });
        let jar = mod_jar(s, name, body, tweaker);
        let mut cmd = command_with_cp(s, &jar, cp);
        cmd.env_remove("DECAF_ARCHIVE_MODE");
        run_report(cmd)
    };
    let refused = |report: &Value, member: &str| {
        let reason = format!("class tweaker method {member}");
        assert!(
            report["failed"][0].as_str().unwrap().contains(&reason),
            "{report}"
        );
        assert_eq!(report["verdict"], "refused", "{report}");
        assert_eq!(report["unknown_host_call_count"], 0, "{report}");
    };
    let states = Some((POI, "getBlockStates", DESC));
    let reference = |owner: &str, method: &str| {
        format!(
            "java.util.function.Function<net.minecraft.world.level.block.Block, Object> f = {}::{method}; f.apply(null);",
            owner.replace('/', ".")
        )
    };

    // The fixture is not the pinned surface, so the route itself counts both calls.
    let opened = launch(
        "poi_open",
        r#"
        java.util.function.Function<net.minecraft.world.level.block.Block, Object> f =
            net.minecraft.world.entity.ai.village.poi.PoiTypes::getBlockStates;
        f.apply(null);
        net.minecraft.world.entity.ai.village.poi.PoiTypes.getBlockStates(null);
        try {
            net.minecraft.world.entity.ai.village.poi.PoiTypes.getBlockStates(null, 0);
            throw new AssertionError("opened the overload");
        } catch (IllegalAccessError expected) {}
        try {
            net.minecraft.world.entity.ai.village.poi.PoiTypes.otherStates(null);
            throw new AssertionError("opened its neighbour");
        } catch (IllegalAccessError expected) {}
        "#,
        states,
        cp,
    );
    assert_eq!(opened["failed"], serde_json::json!([]), "{opened}");
    assert_eq!(opened["bridge_refusals"], serde_json::json!([]), "{opened}");
    assert_eq!(
        opened["unknown_host_calls"],
        serde_json::json!([[format!("{POI}#getBlockStates{DESC}"), 2]]),
        "{opened}"
    );

    // Without the row, the call fails as on Fabric and counts nothing.
    let bare = launch(
        "poi_bare",
        "net.minecraft.world.entity.ai.village.poi.PoiTypes.getBlockStates(null);",
        None,
        cp,
    );
    assert!(
        bare["failed"][0]
            .as_str()
            .unwrap()
            .contains("IllegalAccessError"),
        "{bare}"
    );
    assert_eq!(bare["unknown_host_call_count"], 0, "{bare}");

    // A shim class served from outside the indexed jar is never opened.
    let shadow = launch(
        "poi_shadow",
        &reference(POI, "getBlockStates"),
        states,
        "game:runtime:shims/shims.jar",
    );
    refused(&shadow, &format!("{POI}#getBlockStates{DESC}"));

    // Exact rows for anything else plan as before.
    for (name, owner, method) in [
        ("poi_neighbour", POI, "otherStates"),
        ("poi_elsewhere", OTHER, "getBlockStates"),
    ] {
        let report = launch(
            name,
            &reference(owner, method),
            Some((owner, method, DESC)),
            cp,
        );
        refused(&report, &format!("{owner}#{method}{DESC}"));
    }
    let overload = launch(
        "poi_overload",
        "java.util.function.BiFunction<net.minecraft.world.level.block.Block, Integer, Object> f = net.minecraft.world.entity.ai.village.poi.PoiTypes::getBlockStates; f.apply(null, 0);",
        Some((POI, "getBlockStates", OVERLOAD)),
        cp,
    );
    refused(&overload, &format!("{POI}#getBlockStates{OVERLOAD}"));
}

/// Puzzles Lib's rows open `SessionSearchTrees.Key`, a stateless private member class, and its
/// constructor. Both rows are needed. Every construction still counts through its route, and
/// neither a class with state nor a static method taking the key opens with it.
#[test]
fn identity_member_class_opens_with_its_constructor() {
    const KEY: &str = "net/minecraft/fixture/Tokens$Key";
    const HELD: &str = "net/minecraft/fixture/Tokens$Held";
    const TAKE: &str = "(Lnet/minecraft/fixture/Tokens$Key;)V";
    let s = surface();
    let cp = "runtime:shims/shims.jar";
    let class = |name: &str| format!("accessible class {name}");
    let constructor = |name: &str| format!("accessible method {name} <init> ()V");
    let launch = |name: &str, body: &str, rows: &[String], cp: &str| {
        let tweaker = (!rows.is_empty()).then(|| {
            write(
                &s.dir.join(format!("{name}.ct")),
                &format!("classTweaker v2 official\n{}\n", rows.join("\n")),
            )
        });
        let jar = mod_jar(s, name, body, tweaker);
        let mut cmd = command_with_cp(s, &jar, cp);
        cmd.env_remove("DECAF_ARCHIVE_MODE");
        run_report(cmd)
    };

    let opened = launch(
        "identity_open",
        r#"
        java.util.function.Supplier<net.minecraft.fixture.Tokens.Key> make =
            () -> new net.minecraft.fixture.Tokens.Key();
        var first = make.get();
        if (first == make.get() || first.getClass() != net.minecraft.fixture.Tokens.Key.class)
            throw new AssertionError("wrong key identity");
        if ((net.minecraft.fixture.Tokens.Key.class.getModifiers() & 1) == 0)
            throw new AssertionError("inner class entry not open");
        KEPT = first;
        net.minecraft.fixture.Tokens.take(first);
        "#,
        &[
            class(KEY),
            constructor(KEY),
            format!("accessible method net/minecraft/fixture/Tokens take {TAKE}"),
        ],
        cp,
    );
    assert_eq!(opened["failed"], serde_json::json!([]), "{opened}");
    assert_eq!(opened["bridge_refusals"], serde_json::json!([]), "{opened}");
    assert_eq!(
        counts(&opened),
        // Sorted, and `#` comes before `$`.
        [
            format!("net/minecraft/fixture/Tokens#take{TAKE}"),
            format!("{KEY}#<init>()V"),
        ],
        "{opened}"
    );
    assert_eq!(opened["unknown_host_call_count"], 3, "{opened}");

    let make = "KEPT = new net.minecraft.fixture.Tokens.Key();";
    // Without a row, the call fails as on Fabric and counts nothing.
    let bare = launch("identity_bare", make, &[], cp);
    assert!(
        bare["failed"][0]
            .as_str()
            .unwrap()
            .contains("IllegalAccessError"),
        "{bare}"
    );
    assert_eq!(bare["unknown_host_call_count"], 0, "{bare}");

    // The static method stays private even with its own row: its handle still refuses.
    let handle = launch(
        "identity_handle",
        "java.util.function.Consumer<net.minecraft.fixture.Tokens.Key> f = net.minecraft.fixture.Tokens::take; f.accept(null);",
        &[
            class(KEY),
            constructor(KEY),
            format!("accessible method net/minecraft/fixture/Tokens take {TAKE}"),
        ],
        cp,
    );
    let held = "KEPT = new net.minecraft.fixture.Tokens.Held();";
    let both = [class(KEY), constructor(KEY)];
    for (report, reason) in [
        (
            handle,
            format!("class tweaker method net/minecraft/fixture/Tokens#take{TAKE}"),
        ),
        (
            launch("identity_class", make, &both[..1], cp),
            format!("class tweaker accessible class {KEY}"),
        ),
        (
            launch("identity_ctor", make, &both[1..], cp),
            format!("class tweaker accessible class {KEY}"),
        ),
        (
            launch(
                "identity_shadow",
                make,
                &both,
                "game:runtime:shims/shims.jar",
            ),
            format!("class tweaker accessible class {KEY}"),
        ),
        (
            launch("identity_held", held, &[class(HELD), constructor(HELD)], cp),
            format!("class tweaker accessible class {HELD}"),
        ),
    ] {
        assert!(
            report["failed"][0].as_str().unwrap().contains(&reason),
            "{report}"
        );
        assert_eq!(report["verdict"], "refused", "{report}");
        assert_eq!(report["unknown_host_call_count"], 0, "{report}");
    }
}

/// Better Nether's rows open `DripParticle.DripHangParticle`, a private member class a particle of
/// its own extends. The class row alone lets the JVM define the subclass, as on Fabric. Making one
/// needs the constructor's row and counts through its route. On Fabric the constructor's row opens
/// the class as well; Decaf wants both rows and refuses a mod that has only that one.
#[test]
fn member_class_opens_for_a_mods_subclass() {
    const HANGING: &str = "net/minecraft/fixture/Drips$Hanging";
    const FIXED: &str = "net/minecraft/fixture/Drips$Fixed";
    let s = surface();
    let cp = "runtime:shims/shims.jar";
    let class = |name: &str| format!("accessible class {name}");
    let constructor = |name: &str| format!("accessible method {name} <init> (I)V");
    let hidden = || format!("accessible method {HANGING} hidden ()I");
    let launch = |name: &str, body: &str, rows: &[String], cp: &str| {
        let tweaker = (!rows.is_empty()).then(|| {
            write(
                &s.dir.join(format!("{name}.ct")),
                &format!("classTweaker v2 official\n{}\n", rows.join("\n")),
            )
        });
        let jar = mod_jar(s, name, body, tweaker);
        let mut cmd = command_with_cp(s, &jar, cp);
        cmd.env_remove("DECAF_ARCHIVE_MODE");
        run_report(cmd)
    };
    let own = |parent: &str, rest: &str| {
        format!(
            r#"class Own extends net.minecraft.fixture.Drips.{parent} {{
                Own() {{ super(4); }}
                int mine() {{ return 7; }}
            }}
            {rest}"#
        )
    };
    let link = r#"KEPT = new Own[1];
        if (Own.class.getSuperclass().getSuperclass() != net.minecraft.fixture.Drips.class)
            throw new AssertionError("wrong parents");"#;
    let make = r#"Own made = new Own();
        KEPT = made;
        if (made.mine() != 7) throw new AssertionError("wrong override");
        if ((net.minecraft.fixture.Drips.Hanging.class.getModifiers() & 1) == 0)
            throw new AssertionError("inner class entry not open");"#;

    // Defining the subclass runs nothing of the game's.
    let linked = launch("base_link", &own("Hanging", link), &[class(HANGING)], cp);
    assert_eq!(linked["failed"], serde_json::json!([]), "{linked}");
    assert_eq!(linked["unknown_host_call_count"], 0, "{linked}");

    let made = launch(
        "base_make",
        &own("Hanging", make),
        &[class(HANGING), constructor(HANGING)],
        cp,
    );
    assert_eq!(made["failed"], serde_json::json!([]), "{made}");
    assert_eq!(counts(&made), [format!("{HANGING}#<init>(I)V")], "{made}");
    assert_eq!(made["unknown_host_call_count"], 1, "{made}");

    // Another widened member of the open class still counts at its site.
    let called = launch(
        "base_member",
        "java.util.function.ToIntFunction<net.minecraft.fixture.Drips.Hanging> f = h -> h.hidden(); f.applyAsInt(new net.minecraft.fixture.Drips.Hanging(1));",
        &[class(HANGING), constructor(HANGING), hidden()],
        cp,
    );
    assert_eq!(
        counts(&called),
        [
            format!("{HANGING}#<init>(I)V"),
            format!("{HANGING}#hidden()I"),
        ],
        "{called}"
    );

    let both = [class(HANGING), constructor(HANGING)];
    // Without any row the JVM refuses the subclass, and without the constructor's its `super` call,
    // as on Fabric.
    for (name, body, rows, reason) in [
        (
            "base_bare",
            link,
            &[][..],
            "IllegalAccessError: class fixture.",
        ),
        (
            "base_class",
            make,
            &both[..1],
            "tried to access method 'void net.minecraft.fixture.Drips$Hanging.<init>(int)'",
        ),
    ] {
        let report = launch(name, &own("Hanging", body), rows, cp);
        assert!(
            report["failed"][0].as_str().unwrap().contains(reason),
            "{reason}: {report}"
        );
        assert_eq!(report["unknown_host_call_count"], 0, "{report}");
    }

    let closed = format!("{HANGING}, which only a class tweaker makes accessible");
    for (report, reason) in [
        // Needlessly: `AccessWidenerImpl` makes the class of an accessible constructor accessible.
        (
            launch("base_ctor", &own("Hanging", link), &both[1..], cp),
            closed.clone(),
        ),
        (
            launch(
                "base_shadow",
                &own("Hanging", link),
                &both,
                "game:runtime:shims/shims.jar",
            ),
            closed,
        ),
        // A final class stays closed: an `accessible` row does not remove the flag.
        (
            launch("base_final", &own("Fixed", link), &[class(FIXED)], cp),
            format!("{FIXED}, which only a class tweaker makes accessible"),
        ),
    ] {
        assert!(
            report["failed"][0].as_str().unwrap().contains(&reason),
            "{reason}: {report}"
        );
        assert_eq!(report["unknown_host_call_count"], 0, "{report}");
    }
}

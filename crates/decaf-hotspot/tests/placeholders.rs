//! H2's counted placeholders (docs/hotspot/bridge.md, "Placeholders"), each kind on both
//! runtimes. Every scenario is a Fabric jar whose `main` entrypoint reads a counted call's
//! answer from a small synthetic surface (`tests/placeholders/facts.txt`) that no host
//! model knows, so the call is counted on both sides and its answer is a placeholder
//! (#705). A scenario either stores, passes and returns the placeholder, and both runtimes
//! run the entrypoint, or uses it, and both refuse, naming the same counted call. The
//! interpreter runs in process (`NativeJar::execute`), HotSpot through `decaf-hotspot run`.
//!
//! The surface (`tests/placeholders/api/` is the API mods compile against, as real mods
//! compile against the game; they run against the shims ShimGen makes from the facts):
//! - `fixture/api/Spec`, an interface: a generated placeholder implements it.
//! - `fixture/api/Base`, an abstract class, and `fixture/api/Thing`, a concrete class with
//!   a field: a generated placeholder extends the shim, and a native refuses it as a
//!   receiver or argument, the field accessor included.
//! - `fixture/api/Token`, a final class: a placeholder is the shim class itself, allocated
//!   without a constructor and marked (`Placeholders.isPlaceholder`). The two-argument
//!   ShimGen keeps neither `ABSTRACT` nor `FINAL`, so `build_surface` sets `FINAL` on the
//!   shim (`tests/placeholders/SetFinal.java`) as the full ShimGen keeps it. `Base` still
//!   crosses as a generated subclass.
//! - `fixture/api/Sources`, the static routes that answer them.
use horizon_native_java::{NativeError, NativeJar, StdHost};
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// What a scenario's entrypoint does with its placeholder.
enum Outcome {
    /// Stores, passes or returns it: both runtimes run the entrypoint.
    Runs,
    /// Uses it: both refuse, naming `call`. HotSpot's refusal names the use's `site`, when
    /// given (a native's own site is the bridge's business, not this test's). HotSpot's
    /// failure is the stage guard's: the raised refusal's own text, `<site>: <text>`, which
    /// it reports even when the mod caught the refusal.
    Refused {
        call: &'static str,
        site: Option<&'static str>,
    },
}

const SPEC: &str = "fixture/api/Sources#spec()Lfixture/api/Spec;";
const BASE: &str = "fixture/api/Sources#base()Lfixture/api/Base;";
const THING: &str = "fixture/api/Sources#thing()Lfixture/api/Thing;";
const TOKEN: &str = "fixture/api/Sources#token()Lfixture/api/Token;";
const WEIGH: &str = "fixture/api/Sources#weigh(Lfixture/api/Thing;)I";
const TO_STRING: &str = "java/lang/Object#toString()Ljava/lang/String;";
const HASH_CODE: &str = "java/lang/Object#hashCode()I";
const EQUALS: &str = "java/lang/Object#equals(Ljava/lang/Object;)Z";
const GET_CLASS: &str = "java/lang/Object#getClass()Ljava/lang/Class;";
const REQUIRE_NON_NULL: &str =
    "java/util/Objects#requireNonNull(Ljava/lang/Object;)Ljava/lang/Object;";

/// Each scenario: its name, the body of `onInitialize`, what happens, and the calls both
/// runtimes count. `KEPT` is a static `Object` field the body may store into, and
/// `Holder.SPEC` a `static final Spec` initialised from `Sources.spec()`.
fn scenarios() -> Vec<(&'static str, &'static str, Outcome, Vec<&'static str>)> {
    use Outcome::*;
    let used = |call, site| Refused {
        call,
        site: Some(site),
    };
    vec![
        // An interface placeholder in a `static final`, stored and used later.
        (
            "static_final_kept",
            "KEPT = pass(Holder.SPEC);",
            Runs,
            vec![SPEC],
        ),
        (
            "static_final_used",
            "KEPT = Holder.SPEC; ((Spec) KEPT).name();",
            used(SPEC, "checkcast fixture/api/Spec"),
            vec![SPEC],
        ),
        (
            "static_final_called",
            "Spec spec = Holder.SPEC; spec.name();",
            used(SPEC, "fixture/api/Spec#name()Ljava/lang/String;"),
            vec![SPEC],
        ),
        // `toString`, `hashCode` and `equals` refuse too.
        (
            "to_string",
            "Sources.spec().toString();",
            used(SPEC, TO_STRING),
            vec![SPEC],
        ),
        (
            "hash_code",
            "Sources.spec().hashCode();",
            used(SPEC, HASH_CODE),
            vec![SPEC],
        ),
        (
            "equals",
            "Sources.spec().equals(new Object());",
            used(SPEC, EQUALS),
            vec![SPEC],
        ),
        // A lambda capturing a placeholder, kept, then called.
        (
            "lambda_kept",
            "Spec spec = Sources.spec(); Supplier<Spec> s = () -> spec; KEPT = s;",
            Runs,
            vec![SPEC],
        ),
        (
            "lambda_used",
            "Spec spec = Sources.spec(); Runnable r = () -> spec.name(); r.run();",
            used(SPEC, "fixture/api/Spec#name()Ljava/lang/String;"),
            vec![SPEC],
        ),
        // A placeholder in a collection: `a_placeholder_in_a_collection` below.
        // An abstract shim class.
        (
            "abstract_kept",
            "KEPT = pass(Sources.base());",
            Runs,
            vec![BASE],
        ),
        (
            "abstract_used",
            "Sources.base().size();",
            used(BASE, "fixture/api/Base#size()I"),
            vec![BASE],
        ),
        // A concrete shim class: kept, passed to another host route, called, its field read.
        (
            "concrete_kept",
            "KEPT = pass(Sources.thing());",
            Runs,
            vec![THING],
        ),
        // Passed to another host route that neither runtime knows: that call is counted
        // too, and its primitive answer is the counted neutral one on both.
        (
            "concrete_argument",
            "KEPT = Sources.weigh(Sources.thing());",
            Runs,
            vec![THING, WEIGH],
        ),
        (
            "concrete_called",
            "Sources.thing().weight();",
            Refused {
                call: THING,
                site: None,
            },
            vec![THING],
        ),
        (
            "concrete_field",
            "KEPT = Sources.thing().mass;",
            Refused {
                call: THING,
                site: None,
            },
            vec![THING],
        ),
        // A final shim class, allocated as itself and marked: kept, called (the bridge
        // refuses the receiver), and every use the guard sees, its inherited `Object`
        // methods included.
        (
            "final_kept",
            "KEPT = pass(Sources.token());",
            Runs,
            vec![TOKEN],
        ),
        (
            "final_called",
            "Sources.token().id();",
            Refused {
                call: TOKEN,
                site: None,
            },
            vec![TOKEN],
        ),
        (
            "final_null_check",
            "if (Sources.token() == null) KEPT = \"null\";",
            used(TOKEN, "ifnonnull"),
            vec![TOKEN],
        ),
        (
            "final_identity",
            "Object token = Sources.token(); if (token == OTHER) KEPT = token;",
            used(TOKEN, "=="),
            vec![TOKEN],
        ),
        (
            "final_instance_of",
            "Object token = Sources.token(); if (token instanceof Token) KEPT = token;",
            used(TOKEN, "instanceof fixture/api/Token"),
            vec![TOKEN],
        ),
        (
            "final_checkcast",
            "Object token = pass(Sources.token()); KEPT = (Token) token;",
            used(TOKEN, "checkcast fixture/api/Token"),
            vec![TOKEN],
        ),
        (
            "final_synchronized",
            "synchronized (Sources.token()) { KEPT = OTHER; }",
            used(TOKEN, "monitorenter"),
            vec![TOKEN],
        ),
        (
            "final_to_string",
            "Sources.token().toString();",
            used(TOKEN, TO_STRING),
            vec![TOKEN],
        ),
        (
            "final_hash_code",
            "Sources.token().hashCode();",
            used(TOKEN, HASH_CODE),
            vec![TOKEN],
        ),
        (
            "final_equals",
            "Sources.token().equals(OTHER);",
            used(TOKEN, EQUALS),
            vec![TOKEN],
        ),
        (
            "final_get_class",
            "KEPT = Sources.token().getClass();",
            used(TOKEN, GET_CLASS),
            vec![TOKEN],
        ),
        // What the JVM checks without a call, refused by H2's load-time guard.
        (
            "null_check",
            "if (Sources.spec() == null) KEPT = \"null\";",
            used(SPEC, "ifnonnull"),
            vec![SPEC],
        ),
        (
            "identity",
            "Object spec = Sources.spec(); if (spec == OTHER) KEPT = spec;",
            used(SPEC, "=="),
            vec![SPEC],
        ),
        (
            "instance_of",
            "Object spec = Sources.spec(); if (spec instanceof Runnable) KEPT = spec;",
            used(SPEC, "instanceof java/lang/Runnable"),
            vec![SPEC],
        ),
        (
            "synchronized",
            "synchronized (Sources.spec()) { KEPT = OTHER; }",
            used(SPEC, "monitorenter"),
            vec![SPEC],
        ),
        // Calls and bootstraps that observe an operand without asking it.
        (
            "get_class",
            "KEPT = Sources.spec().getClass();",
            used(SPEC, GET_CLASS),
            vec![SPEC],
        ),
        (
            "identity_hash",
            "KEPT = System.identityHashCode(Sources.spec());",
            used(
                SPEC,
                "java/lang/System#identityHashCode(Ljava/lang/Object;)I",
            ),
            vec![SPEC],
        ),
        (
            "require_non_null",
            "KEPT = Objects.requireNonNull(Sources.spec());",
            used(SPEC, REQUIRE_NON_NULL),
            vec![SPEC],
        ),
        (
            "objects_is_null",
            "KEPT = Objects.isNull(Sources.spec());",
            used(SPEC, "java/util/Objects#isNull(Ljava/lang/Object;)Z"),
            vec![SPEC],
        ),
        (
            "objects_equals",
            "KEPT = Objects.equals(OTHER, Sources.spec());",
            used(
                SPEC,
                "java/util/Objects#equals(Ljava/lang/Object;Ljava/lang/Object;)Z",
            ),
            vec![SPEC],
        ),
        // javac checks a bound method reference's receiver with `requireNonNull`.
        (
            "method_ref_bound",
            "Supplier<String> name = Sources.spec()::name; KEPT = name;",
            used(SPEC, REQUIRE_NON_NULL),
            vec![SPEC],
        ),
        // An unnamed pattern does not cast the selector. javac checks it with
        // `requireNonNull` before `typeSwitch` (whose bootstrap is guarded too).
        (
            "pattern_switch_unnamed",
            "Object spec = Sources.spec(); KEPT = switch (spec) { case Runnable _ -> 1; case Spec _ -> 2; default -> 3; };",
            used(SPEC, REQUIRE_NON_NULL),
            vec![SPEC],
        ),
        // Arrays: an `Object[]` keeps it, as a collection does; a typed array checks the
        // store against its component, which refuses it.
        (
            "object_array_store",
            "Object[] array = new Object[1]; array[0] = Sources.spec(); KEPT = array;",
            Runs,
            vec![SPEC],
        ),
        (
            "typed_array_store",
            "Spec[] array = new Spec[1]; array[0] = Sources.spec(); KEPT = array;",
            used(SPEC, "aastore fixture/api/Spec"),
            vec![SPEC],
        ),
        (
            "typed_array_copy",
            "Object[] from = {Sources.spec()}; Spec[] to = new Spec[1]; System.arraycopy(from, 0, to, 0, 1); KEPT = to;",
            used(SPEC, "java/lang/System#arraycopy"),
            vec![SPEC],
        ),
        // A refusal the mod catches still stops the stage.
        (
            "caught_call",
            "try { Sources.spec().name(); } catch (Throwable t) { KEPT = t; }",
            used(SPEC, "fixture/api/Spec#name()Ljava/lang/String;"),
            vec![SPEC],
        ),
        (
            "caught_guard",
            "try { if (Sources.spec() == null) KEPT = \"null\"; } catch (Throwable t) { KEPT = t; }",
            used(SPEC, "ifnonnull"),
            vec![SPEC],
        ),
        (
            "caught_final",
            "try { Sources.token().hashCode(); } catch (Throwable t) { KEPT = t; }",
            used(TOKEN, HASH_CODE),
            vec![TOKEN],
        ),
    ]
}

/// A placeholder in a collection, kept, then read back and used. HotSpot's list is the
/// JDK's: it stores the placeholder, and `get` hands the same one back, which refuses its
/// `toString` naming `Sources#spec`. The interpreter's list model does not store an unknown
/// value: it counts `List#add`, and `get` answers that list's own counted placeholder, so
/// its refusal names `List#get`. Both runtimes run the kept case, refuse the used one and
/// never answer silently; they differ in what they count. HotSpot is the JDK's answer.
#[test]
fn a_placeholder_in_a_collection() {
    let work = tempfile::tempdir().unwrap();
    let work = work.path();
    build_surface(work);
    let add = "java/util/List#add(Ljava/lang/Object;)Z";
    let get = "java/util/List#get(I)Ljava/lang/Object;";
    let store = "List<Object> list = new ArrayList<>(); list.add(Sources.spec());";
    let kept = mod_jar(work, "collection_kept", &format!("{store} KEPT = list;"));
    let (result, counted) = interpreter(&kept);
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(counted, [(SPEC.into(), 1), (add.into(), 1)]);
    let report = hotspot(work, &kept, &[]);
    assert_eq!(report["failed"], serde_json::json!([]), "{report}");
    assert_eq!(
        report["unknown_host_calls"],
        serde_json::json!([[SPEC, 1]]),
        "{report}"
    );

    let used = mod_jar(
        work,
        "collection_used",
        &format!("{store} list.get(0).toString();"),
    );
    let (result, counted) = interpreter(&used);
    assert!(
        matches!(&result, Err(NativeError::UnknownValueUsed { call }) if call.name == "get"),
        "{result:?}"
    );
    assert_eq!(
        counted,
        [(SPEC.into(), 1), (add.into(), 1), (get.into(), 1)]
    );
    let report = hotspot(work, &used, &[]);
    let text = format!("{TO_STRING}: unknown value from counted host call {SPEC} was used");
    assert!(
        report["failed"][0].as_str().unwrap().contains(&text),
        "{report}"
    );
    assert_eq!(
        report["unknown_host_calls"],
        serde_json::json!([[SPEC, 1]]),
        "{report}"
    );
}

#[test]
fn placeholders_match_the_interpreter() {
    let work = tempfile::tempdir().unwrap();
    let work = work.path();
    build_surface(work);
    let mut differences = Vec::new();
    for (name, body, outcome, counted) in scenarios() {
        let jar = mod_jar(work, name, body);
        let interpreter = interpreter(&jar);
        let hotspot = hotspot(work, &jar, &[]);
        let failed: Vec<&str> = hotspot["failed"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f.as_str().unwrap())
            .collect();
        let hotspot_counted: Vec<(String, usize)> =
            serde_json::from_value(hotspot["unknown_host_calls"].clone()).unwrap();
        let mut expected_counts: Vec<(String, usize)> =
            counted.iter().map(|c| (c.to_string(), 1)).collect();
        expected_counts.sort();
        // The refused call, and what HotSpot's failure names before the interpreter's text.
        let refused = match &outcome {
            Outcome::Runs => None,
            Outcome::Refused {
                call,
                site: Some(site),
            } => Some((*call, format!("{site}: "))),
            Outcome::Refused { call, site: None } => Some((*call, ": ".to_owned())),
        };
        let matches = match refused {
            None => interpreter.0.is_ok() && failed.is_empty(),
            Some((call, before)) => {
                let text = format!("{before}unknown value from counted host call {call} was used");
                let interpreter_ok = matches!(&interpreter.0, Err(NativeError::UnknownValueUsed { call: c })
                    if format!("{}#{}{}", c.owner, c.name, c.descriptor) == call);
                failed.len() == 1 && failed[0].contains(&text) && interpreter_ok
            }
        };
        // A use refusal is not a second count: the call was counted when it returned.
        if !matches
            || interpreter.1 != expected_counts
            || hotspot_counted != expected_counts
            || hotspot["bridge_refusals"] != Value::Array(vec![])
        {
            differences.push(format!(
                "{name}: HotSpot failed {failed:?}, counted {hotspot_counted:?}, refusals {}. \
                 Interpreter {:?}, counted {:?}",
                hotspot["bridge_refusals"], interpreter.0, interpreter.1
            ));
        }
    }
    assert!(differences.is_empty(), "{}", differences.join("\n"));
}

/// A concatenation of a placeholder, either kind. javac converts a non-`String` operand with
/// `String.valueOf` before the concatenation's `invokedynamic`. The interpreter counts that
/// call with the unknown argument and refuses its counted answer, naming `String#valueOf`.
/// HotSpot's guard refuses the argument at the `String.valueOf` call site, naming the call
/// that produced it. Both refuse at the same point; they name a different call and count
/// differently (bridge.md, "Known gaps"). Each side is pinned.
#[test]
fn concatenation_names_a_different_call() {
    let work = tempfile::tempdir().unwrap();
    let work = work.path();
    build_surface(work);
    let value_of = "java/lang/String#valueOf(Ljava/lang/Object;)Ljava/lang/String;";
    for (name, source, call) in [
        ("concat", "Sources.spec()", SPEC),
        ("final_concat", "Sources.token()", TOKEN),
    ] {
        let jar = mod_jar(work, name, &format!("KEPT = \"x\" + {source};"));
        let (result, counted) = interpreter(&jar);
        assert!(
            matches!(&result, Err(NativeError::UnknownValueUsed { call }) if call.owner == "java/lang/String" && call.name == "valueOf"),
            "{name}: {result:?}"
        );
        let mut expected = vec![(call.to_owned(), 1), (value_of.to_owned(), 1)];
        expected.sort();
        assert_eq!(counted, expected, "{name}");
        let report = hotspot(work, &jar, &[]);
        let text = format!("{value_of}: unknown value from counted host call {call} was used");
        assert!(
            report["failed"].as_array().unwrap().len() == 1
                && report["failed"][0].as_str().unwrap().contains(&text),
            "{name}: {report}"
        );
        assert_eq!(
            report["unknown_host_calls"],
            serde_json::json!([[call, 1]]),
            "{report}"
        );
        assert_eq!(report["bridge_refusals"], serde_json::json!([]), "{report}");
    }
}

/// A counted call whose declared type has no Java placeholder (`String`, a box, an array,
/// a final JDK class) still refuses at its return on HotSpot. The call is counted once, so
/// that refusal is not logged a second time.
/// The interpreter stores the value and runs on: the known gap (bridge.md, "Placeholders").
/// Only HotSpot's side is pinned, so a later fix on either side does not fail here.
#[test]
fn final_jdk_types_still_refuse_at_return() {
    let work = tempfile::tempdir().unwrap();
    let work = work.path();
    build_surface(work);
    let label = "fixture/api/Sources#label()Ljava/lang/String;";
    let jar = mod_jar(work, "string_kept", "KEPT = Sources.label();");
    let report = hotspot(work, &jar, &[]);
    let text = format!("encoding an answer: unknown value from counted host call {label} was used");
    assert!(
        report["failed"][0].as_str().unwrap().contains(&text),
        "{report}"
    );
    assert_eq!(report["bridge_refusals"], serde_json::json!([]), "{report}");
    assert_eq!(
        report["unknown_host_calls"],
        serde_json::json!([[label, 1]]),
        "{report}"
    );
}

/// Real pack: a Fabric API module nested in fabric-api.jar declares entrypoints whose classes
/// the host serves as generated shims (`net.fabricmc.fabric.` loads parent-first, so the
/// module's own copy never runs). Before this, all 18 such entrypoints in the real pack
/// failed with "entrypoint class outside the selected mod set". Now each is counted as a
/// host effect Decaf skipped: neither the module's code nor the shim runs. An entrypoint
/// naming a host class that is not a Fabric API shim still fails.
///
/// Only an entrypoint Fabric Loader 0.20.1's `DefaultLanguageAdapter.create` would build is
/// counted (B6). Fabric fails an abstract class, a class-only entry its stage interface is not
/// assignable from, an overloaded `::name` ("Found multiple") and a non-public method, so
/// Decaf fails those too, rather than reporting a hollow run. A class in Fabric API's package
/// served by the host that is not a generated shim (no `(decaf.rt.Marker)` constructor) is
/// outside the mod set.
#[test]
fn fabric_api_module_entrypoints_are_counted() {
    let work = tempfile::tempdir().unwrap();
    let work = work.path();
    build_surface(work);
    // The module's own class, as fabric-api's nested jar carries it: it must never run.
    let dir = work.join("module");
    let source = dir.join("src/net/fabricmc/fabric/impl/fixture/ModuleInit.java");
    fs::create_dir_all(source.parent().unwrap()).unwrap();
    fs::write(
        &source,
        r#"package net.fabricmc.fabric.impl.fixture;
public class ModuleInit {
    public void onInitialize() { throw new AssertionError("OBSERVED module code ran"); }
    public static void init() { throw new AssertionError("OBSERVED module code ran"); }
}"#,
    )
    .unwrap();
    let odd = source.with_file_name("OddInit.java");
    fs::write(
        &odd,
        r#"package net.fabricmc.fabric.impl.fixture;
public class OddInit {
    public void onInitialize() { throw new AssertionError("OBSERVED module code ran"); }
    public static void twice() { throw new AssertionError("OBSERVED module code ran"); }
    public static void twice(int i) { throw new AssertionError("OBSERVED module code ran"); }
    static void hidden() { throw new AssertionError("OBSERVED module code ran"); }
}"#,
    )
    .unwrap();
    let classes = dir.join("classes");
    run(Command::new("javac")
        .args(["--release", "25", "-d"])
        .arg(&classes)
        .arg(&source)
        .arg(&odd));
    // The fixture's facts give Fabric API's classes to the spike generator, which makes every
    // class and method public and concrete. The production surface comes from `ShimGen --full`,
    // which keeps the original class and method flags, and `DefaultLanguageAdapter` reads those.
    // So the entrypoint classes here are generated the production way, from real classes, over
    // the spike copies.
    let api = work.join("fullapi");
    let api_sources = [
        (
            "net/fabricmc/api/ModInitializer.java",
            "package net.fabricmc.api; public interface ModInitializer { void onInitialize(); }",
        ),
        (
            "net/fabricmc/fabric/impl/fixture/ModuleInit.java",
            "package net.fabricmc.fabric.impl.fixture; public class ModuleInit implements net.fabricmc.api.ModInitializer { public void onInitialize() {} public static void init() {} }",
        ),
        (
            "net/fabricmc/fabric/impl/fixture/AbstractInit.java",
            "package net.fabricmc.fabric.impl.fixture; public abstract class AbstractInit implements net.fabricmc.api.ModInitializer { public void onInitialize() {} }",
        ),
        (
            "net/fabricmc/fabric/impl/fixture/OddInit.java",
            "package net.fabricmc.fabric.impl.fixture; public class OddInit { public void onInitialize() {} public static void twice() {} public static void twice(int i) {} static void hidden() {} }",
        ),
    ];
    let mut api_files = Vec::new();
    for (path, text) in api_sources {
        let file = api.join("src").join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, text).unwrap();
        api_files.push(file);
    }
    run(Command::new("javac")
        .args(["--release", "25", "-d"])
        .arg(api.join("classes"))
        .args(&api_files));
    run(Command::new("jar")
        .arg("cf")
        .arg(api.join("api.jar"))
        .arg("-C")
        .arg(api.join("classes"))
        .arg("."));
    fs::create_dir_all(api.join("out")).unwrap();
    run(Command::new("java")
        .arg("-cp")
        .arg(work.join("runtime"))
        .arg("decaf.rt.ShimGen")
        .arg("--full")
        .arg(api.join("out"))
        .arg(api.join("api.jar")));
    run(Command::new("jar")
        .current_dir(work.join("shims"))
        .arg("xf")
        .arg(api.join("out/shims.jar"))
        .args([
            "net/fabricmc/api/ModInitializer.class",
            "net/fabricmc/fabric/impl/fixture/ModuleInit.class",
            "net/fabricmc/fabric/impl/fixture/AbstractInit.class",
            "net/fabricmc/fabric/impl/fixture/OddInit.class",
        ]));
    // A class in Fabric API's package that the host serves but ShimGen did not generate.
    let plain = work.join("plain/net/fabricmc/fabric/impl/fixture/Plain.java");
    fs::create_dir_all(plain.parent().unwrap()).unwrap();
    fs::write(
        &plain,
        r#"package net.fabricmc.fabric.impl.fixture;
public class Plain {
    public static void init() { throw new AssertionError("OBSERVED plain code ran"); }
}"#,
    )
    .unwrap();
    run(Command::new("javac")
        .args(["--release", "25", "-d"])
        .arg(work.join("shims"))
        .arg(&plain));
    let module = |name: &str, entrypoints: &str| {
        fs::write(
            classes.join("fabric.mod.json"),
            format!(
                r#"{{"schemaVersion":1,"id":"{name}","version":"1","entrypoints":{{"main":{entrypoints}}}}}"#
            ),
        )
        .unwrap();
        let jar = dir.join(format!("{name}.jar"));
        run(Command::new("jar")
            .arg("cf")
            .arg(&jar)
            .arg("-C")
            .arg(&classes)
            .arg("."));
        jar
    };
    let jar = module(
        "fabric-fixture-v1",
        r#"["net.fabricmc.fabric.impl.fixture.ModuleInit","net.fabricmc.fabric.impl.fixture.ModuleInit::init"]"#,
    );
    let report = hotspot(work, &jar, &[]);
    assert_eq!(report["failed"], serde_json::json!([]), "{report}");
    assert_eq!(
        report["unknown_host_calls"],
        serde_json::json!([
            ["net/fabricmc/fabric/impl/fixture/ModuleInit#init()V", 1],
            [
                "net/fabricmc/fabric/impl/fixture/ModuleInit#onInitialize()V",
                1
            ]
        ]),
        "{report}"
    );
    let jar = module(
        "fabric-odd-v1",
        r#"["net.fabricmc.fabric.impl.fixture.AbstractInit","net.fabricmc.fabric.impl.fixture.AbstractInit::onInitialize","net.fabricmc.fabric.impl.fixture.OddInit","net.fabricmc.fabric.impl.fixture.OddInit::twice","net.fabricmc.fabric.impl.fixture.OddInit::hidden","net.fabricmc.fabric.impl.fixture.Plain::init"]"#,
    );
    let report = hotspot(work, &jar, &[]);
    assert_eq!(
        report["unknown_host_calls"],
        serde_json::json!([]),
        "{report}"
    );
    let failed = report["failed"].to_string();
    for expected in [
        "AbstractInit fails in Fabric's DefaultLanguageAdapter: the class is abstract",
        "AbstractInit::onInitialize fails in Fabric's DefaultLanguageAdapter: the class is abstract",
        "OddInit fails in Fabric's DefaultLanguageAdapter: it cannot be cast to net.fabricmc.api.ModInitializer",
        "OddInit::twice fails in Fabric's DefaultLanguageAdapter: Fabric finds multiple methods named twice",
        "OddInit::hidden fails in Fabric's DefaultLanguageAdapter: the method is not public",
        "entrypoint class outside the selected mod set: net.fabricmc.fabric.impl.fixture.Plain",
    ] {
        assert!(failed.contains(expected), "{expected}: {report}");
    }
    let jar = module("not-fabric-api", r#"["fixture.api.Init"]"#);
    let report = hotspot(work, &jar, &[]);
    assert!(
        report["failed"]
            .to_string()
            .contains("entrypoint class outside the selected mod set: fixture.api.Init"),
        "{report}"
    );
}

/// The guard's load-time cost, in classes rewritten: with
/// `-Ddecaf.placeholders.unguarded=true` a method whose only rewrite is the guard is left
/// alone, and the guarded scenario then answers its null check silently (the gap the
/// guard closes), with the call still counted. The rewrite cache is off, so both runs
/// rewrite (the cache keys the switch too).
#[test]
fn the_guard_rewrites_and_can_be_measured_without() {
    let work = tempfile::tempdir().unwrap();
    let work = work.path();
    build_surface(work);
    let jar = mod_jar(
        work,
        "null_check",
        "if (Sources.spec() == null) KEPT = \"null\";",
    );
    let guarded = hotspot(work, &jar, &["-Ddecaf.rewrite.cache=off"]);
    let unguarded = hotspot(
        work,
        &jar,
        &[
            "-Ddecaf.rewrite.cache=off",
            "-Ddecaf.placeholders.unguarded=true",
        ],
    );
    assert_eq!(guarded["failed"].as_array().unwrap().len(), 1, "{guarded}");
    assert_eq!(unguarded["failed"], serde_json::json!([]), "{unguarded}");
    for report in [&guarded, &unguarded] {
        assert_eq!(
            report["unknown_host_calls"],
            serde_json::json!([[SPEC, 1]]),
            "{report}"
        );
    }
    assert!(
        guarded["timing"]["classes_transformed"].as_u64()
            > unguarded["timing"]["classes_transformed"].as_u64(),
        "{guarded}\n{unguarded}"
    );
}

/// The decaf runtime and the surface's shims, as `tests/neoforge/build.sh` builds them,
/// and the compile-time API.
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
    run(Command::new("java")
        .args(["-cp"])
        .arg(work.join("runtime"))
        .arg("decaf.rt.ShimGen")
        .arg(root.join("tests/placeholders/facts.txt"))
        .arg(work.join("shims")));
    // `Token` is final, as the full ShimGen keeps it (see the module docs).
    run(Command::new("java")
        .arg(root.join("tests/placeholders/SetFinal.java"))
        .arg(work.join("shims/fixture/api/Token.class")));
    run(Command::new("javac")
        .args(["--release", "25", "-d"])
        .arg(work.join("api"))
        .args(walk(&root.join("tests/placeholders/api"))));
}

/// A Fabric jar whose `main` entrypoint `fixture.Mod` runs `body`.
fn mod_jar(work: &Path, name: &str, body: &str) -> PathBuf {
    let dir = work.join(name);
    let classes = dir.join("classes");
    fs::create_dir_all(classes.join("fixture")).unwrap();
    fs::write(
        classes.join("fabric.mod.json"),
        format!(
            r#"{{"schemaVersion":1,"id":"{}","version":"1","entrypoints":{{"main":["fixture.Mod"]}}}}"#,
            name.replace('_', "-")
        ),
    )
    .unwrap();
    let source = dir.join("Mod.java");
    fs::write(
        &source,
        format!(
            r#"package fixture;
import fixture.api.*;
import java.util.*;
import java.util.function.*;
public class Mod {{
    static Object KEPT;
    static final Object OTHER = new Object();
    static final class Holder {{ static final Spec SPEC = Sources.spec(); }}
    static Object pass(Object value) {{ return value; }}
    public void onInitialize() {{ {body} }}
}}"#
        ),
    )
    .unwrap();
    run(Command::new("javac")
        .args(["--release", "25", "-cp"])
        .arg(work.join("api"))
        .arg("-d")
        .arg(&classes)
        .arg(&source));
    let jar = dir.join(format!("{name}.jar"));
    run(Command::new("jar")
        .arg("cf")
        .arg(&jar)
        .arg("-C")
        .arg(&classes)
        .arg("."));
    jar
}

/// The interpreter's run of the jar's `main` entrypoints, and the calls it counted.
fn interpreter(jar: &Path) -> (Result<(), NativeError>, Vec<(String, usize)>) {
    // The decoded interpreter frames need the same native stack as the CLI worker.
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .stack_size(32 * 1024 * 1024)
            .spawn_scoped(scope, || {
                let jar = NativeJar::from_path(jar).unwrap();
                let mut host = jar
                    .try_seed_host(StdHost::with_counted_history().with_environment_type("SERVER"))
                    .unwrap();
                let entries = jar.discover_entrypoints_on("main", "SERVER");
                assert_eq!(entries.len(), 1);
                let entry = &entries[0];
                let result = jar
                    .execute(&entry.class, entry.method.as_deref(), "main", &mut host)
                    .map(|_| ());
                let mut counted = host.unknown_host_calls();
                counted.sort();
                (result, counted)
            })
            .unwrap()
            .join()
            .unwrap()
    })
}

/// `decaf-hotspot run`'s report for the jar's `main` entrypoints. `jvm` options go to the
/// embedded VM through `DECAF_JVM_OPTS`.
fn hotspot(work: &Path, jar: &Path, jvm: &[&str]) -> Value {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut command = Command::new(env!("CARGO_BIN_EXE_decaf-hotspot"));
    command
        .current_dir(work)
        .args(["run", "--kind", "main", "--facts"])
        .arg(root.join("tests/placeholders/facts.txt"))
        .env("DECAF_SPIKE_FACTS", "1")
        .args(["--cp", "runtime:shims"]);
    if !jvm.is_empty() {
        command.env("DECAF_JVM_OPTS", jvm.join(" "));
    }
    let output = command.arg(jar).output().unwrap();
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

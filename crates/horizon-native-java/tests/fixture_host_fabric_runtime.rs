//! Fabric Loader's and Fabric API's library singletons are typed handles
//! (`Value::Host`, #156 P6c, `host_fabric_runtime.rs`): the loader, its
//! `MappingResolver`, `EnvType`, entrypoint containers and instances, the
//! `PayloadTypeRegistry`s and the `ResourceLoader`s, on a `javac` fixture.
//!
//! `fixtures/fabric_runtime/demo/Loader.java` runs unchanged on both sides:
//! Horizon passes what `FabricLoader.getInstance()` answers on a dedicated
//! server whose run declares the `main` entrypoint `demo.Probe` of mod
//! `probe-fixture` (the fixture jar's own `fabric.mod.json`); the oracle
//! passes Fabric Loader 0.19.5's own objects (see [`ORACLE`]). The stubs under
//! `fixtures/fabric_runtime/stubs/` exist only for `javac`.

#[path = "support/javac_fixture.rs"]
mod javac_fixture;

use horizon_native_java::StdHost;

/// What `FabricOracle` printed on Java 25 (Temurin 25.0.5, `javac --release
/// 21`), the same on two runs. It runs Fabric Loader 0.19.5's own
/// `FabricLoaderImpl.INSTANCE` on a dedicated server: a launcher answering
/// the side, the mapping configuration (runtime namespace `official`) and
/// class loading, and the mod `probe-fixture` (`ModContainerImpl` from
/// `ModCandidateImpl.createPlain`) added to the loader's mod map and to its
/// `EntrypointStorage` with the default language adapter, as `setupMods`
/// does, for `"entrypoints":{"main":["demo.Probe"]}` (Fabric's parser takes
/// only the list form; the fixture jar's string form means the same), then
/// run with `invokeEntrypoints("main", ModInitializer.class,
/// ModInitializer::onInitialize)` (Horizon runs the same entrypoint). Fabric
/// API 0.165.0's `fabric-api-base`, `fabric-networking-api-v1` and
/// `fabric-resource-loader-v1` and the 26.3 server are on the class path.
const ORACLE: &str = "\
entrypointSelf=truetruetruetruetruetruetrue|truefalsefalse
loader=truetruetruetruetruetrueartruefalse|truetruefalse
envType=CLIENT|CLIENT01-1sCLIENT0SERVER12true|truetruetruefalsetrue|[CLIENT, SERVER]CLIENTcnull11
envClass=CCE|truenet.fabricmc.api.EnvTypejava.lang.Enumfalse
payloads=truefalsefalsetruetruepnulltrue
resources=truefalsetruetruednull
entrypoints=1trueprobe-fixturetrue0true
invokeAll=demo.Probe;
invokeWrong=RuntimeException:Could not execute entrypoint stage 'main' due to errors, provided by 'probe-fixture' at 'demo.Probe'!:EntrypointException
invokeFailure=RuntimeException:Could not execute entrypoint stage 'main' due to errors, provided by 'probe-fixture' at 'demo.Probe'!:IllegalStateException:1
invokeFailureSuppressed=RuntimeException:Could not execute entrypoint stage 'main' due to errors, provided by 'probe-fixture' at 'demo.Probe'!:IllegalStateException:1:0:none
invokeConstructorFailure=RuntimeException:Could not execute entrypoint stage 'main' due to errors, provided by 'probe-fixture' at 'demo.Throwing'!;EntrypointException:Exception while loading entries for entrypoint 'main' provided by 'probe-fixture';LanguageAdapterException:Could not instantiate class demo.Throwing!;InvocationTargetException:null;IllegalStateException:ctor boom
otherTypes=false|EntrypointException:Exception while loading entries for entrypoint 'main' provided by 'probe-fixture'|EntrypointException:Exception while loading entries for entrypoint 'main' provided by 'probe-fixture'|falsefalsefalse
spelled=Stringtrue-1040676293falsefalsefalsefalsefalsefalsefalsefalsefabric-loader!,Stringtrue-1221724595falsefalsefalsefalsefalsefalsefalsefalsefabric-mapping-resolver!,Stringtrue1990584267falsefalsefalsefalsefalsefalsefalsefalseCLIENT!,Stringtrue-1852497085falsefalsefalsefalsefalsefalsefalsefalseSERVER!,Stringtrue3145783falsefalsefalsefalsefalsefalsefalsefalsefli:!,Stringtrue-952377214falsefalsefalsefalsefalsefalsefalsefalsefenv:rSERVER!,Stringtrue1041408092falsefalsefalsefalsefalsefalsefalsefalsefpt:rplayToClient!,Stringtrue-116919410falsefalsefalsefalsefalsefalsefalsefalsefrl:rSERVER_DATA!,falsefalsefalsefabric-entrypoint/main/demo/Probe/probe-fixture!,falsefalsefalsefabric-payload-types/playToClient!,falsefalsefalsefabric-resource-loader/SERVER_DATA!,falsefalsefalsefabric-entrypoint-instance/demo/Probe!,12sfalse
forged=CCECCE
";

const FIXTURE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/fabric_runtime");

fn expected(method: &str) -> &'static str {
    ORACLE
        .lines()
        .find_map(|line| line.strip_prefix(method)?.strip_prefix('='))
        .unwrap_or_else(|| panic!("no oracle line for {method}"))
}

fn sources() -> Vec<(String, String)> {
    fn walk(dir: &std::path::Path, root: &std::path::Path, out: &mut Vec<(String, String)>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(&path, root, out);
            } else {
                let name = path
                    .strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                out.push((name, std::fs::read_to_string(&path).unwrap()));
            }
        }
    }
    let mut out = Vec::new();
    let root = std::path::Path::new(FIXTURE);
    walk(&root.join("demo"), root, &mut out);
    walk(&root.join("stubs"), &root.join("stubs"), &mut out);
    out
}

/// Run the fixture jar's `main` entrypoint (`demo.Probe`, mod
/// `probe-fixture`) on a dedicated server's host, as the loader does, then
/// `method`: its text and what the run counted.
fn run(test: &str, method: &str) -> (String, Vec<(String, usize)>) {
    let (text, unknown, _) = run_with_output(test, method);
    (text, unknown)
}

/// [`run`], and what the entrypoint printed.
fn run_with_output(test: &str, method: &str) -> (String, Vec<(String, usize)>, String) {
    let sources = sources();
    let sources = sources
        .iter()
        .map(|(name, text)| (name.as_str(), text.as_str()))
        .collect::<Vec<_>>();
    let fixture = javac_fixture::Fixture::build(test, &sources);
    let mut host = fixture.jar.seed_host(
        StdHost::new()
            .with_property("line.separator", "\n")
            .with_environment_type("SERVER"),
    );
    fixture
        .jar
        .execute("demo.Probe", None, "main", &mut host)
        .unwrap_or_else(|error| panic!("main entrypoint failed: {error}"));
    let printed = host.take_stdout();
    let text = if method == "otherTypes" {
        let result = fixture.jar.invoke_method(
            "demo/Probe",
            method,
            "()Ljava/lang/String;",
            None,
            &mut host,
        );
        assert!(
            matches!(
                result,
                Err(horizon_native_java::NativeError::UnknownValueUsed { .. })
            ),
            "{result:?}"
        );
        "refused".to_owned()
    } else if method == "forged" {
        let result = fixture.jar.invoke_method(
            "demo/Probe",
            method,
            "()Ljava/lang/String;",
            None,
            &mut host,
        );
        match result {
            Ok(horizon_native_java::Value::Ref(Some(text))) => text,
            Ok(horizon_native_java::Value::Host(handle))
                if handle.kind() == horizon_native_java::HostKind::UnknownValue =>
            {
                "opaque".into()
            }
            Err(horizon_native_java::NativeError::UnknownValueUsed { .. }) => "refused".into(),
            other => panic!("{other:?}"),
        }
    } else {
        fixture.text_on(&mut host, method)
    };
    (text, host.unknown_host_calls(), printed)
}

/// What `demo.Containers` answers on Fabric Loader 0.19.5, read from its
/// bytecode (`javap -c`, #233 review), since a container can't run outside a
/// loader: `ModContainerImpl.getRootPaths` returns the container's own
/// `roots` field, and `V1ModMetadata.getAuthors`/`getLicense` return its own
/// fields (plain `getfield`s). So each is one object per container or
/// metadata, never another mod's. (Fabric wraps them unmodifiable, which the
/// host doesn't model yet, #238: no probe writes to them.)
const CONTAINERS_ORACLE: &[(&str, &str)] = &[("roots", "TFFTT11"), ("metadata", "FFFF[][]")];

/// Two mods' containers and metadata keep their own collections: `a`'s root
/// paths are still `a`'s after `b`'s are read, each getter answers the same
/// object on every call and a different one per mod (#233 review B1: the cache keyed every handle
/// under its empty text, so all containers shared one list, overwritten on
/// each call). Nothing is counted.
#[test]
fn each_mod_container_keeps_its_own_collections() {
    let sources = sources();
    let sources = sources
        .iter()
        .map(|(name, text)| (name.as_str(), text.as_str()))
        .collect::<Vec<_>>();
    let fixture = javac_fixture::Fixture::build("containers", &sources);
    for (method, expected) in CONTAINERS_ORACLE {
        let mut host = fixture.jar.seed_host(
            StdHost::new()
                .with_sandbox_paths()
                .with_environment_type("SERVER")
                .with_mod("moda", "1.0")
                .with_mod("modb", "1.0"),
        );
        let answer = fixture.jar.invoke_method_with_args(
            "demo/Containers",
            method,
            "()Ljava/lang/String;",
            None,
            &[],
            &mut host,
        );
        if *method == "metadata" {
            assert!(
                matches!(
                    answer,
                    Err(horizon_native_java::NativeError::UnknownValueUsed { .. })
                ),
                "{answer:?}"
            );
            assert!(!host.unknown_host_calls().is_empty());
        } else {
            assert_eq!(
                answer.unwrap(),
                horizon_native_java::Value::Ref(Some((*expected).into()))
            );
            assert!(host.unknown_host_calls().is_empty());
        }
    }
}

/// The expected `UUUUUU` comes from Fabric Loader's bytecode: metadata's
/// collection fields are assigned through `Collections.unmodifiableCollection`
/// and `ModContainerImpl.getRootPaths` returns `Collections.singletonList`.
/// Both wrappers throw `UnsupportedOperationException` from every mutator.
#[test]
fn metadata_collections_reject_mutation() {
    let sources = sources();
    let sources = sources
        .iter()
        .map(|(name, text)| (name.as_str(), text.as_str()))
        .collect::<Vec<_>>();
    let fixture = javac_fixture::Fixture::build("metadata-mutators", &sources);
    let mut host = fixture.jar.seed_host(
        StdHost::new()
            .with_sandbox_paths()
            .with_environment_type("SERVER")
            .with_mod("moda", "1.0")
            .with_mod("modb", "1.0"),
    );
    let result = fixture.jar.invoke_method_with_args(
        "demo/Containers",
        "mutators",
        "()Ljava/lang/String;",
        None,
        &[],
        &mut host,
    );
    assert!(
        matches!(
            &result,
            Err(horizon_native_java::NativeError::UnknownValueUsed { .. })
        ),
        "result={result:?}"
    );
    assert!(
        host.unknown_host_calls()
            .iter()
            .any(|(call, _)| call.contains("ModMetadata#getLicense")),
        "{:?}",
        host.unknown_host_calls()
    );
}

#[test]
fn unmodifiable_collection_keeps_object_equality_and_delegates_text() {
    let sources = sources();
    let sources = sources
        .iter()
        .map(|(name, text)| (name.as_str(), text.as_str()))
        .collect::<Vec<_>>();
    let fixture = javac_fixture::Fixture::build("metadata-wrapper", &sources);
    let mut host = fixture.jar.seed_host(
        StdHost::new()
            .with_sandbox_paths()
            .with_environment_type("SERVER")
            .with_mod("moda", "1.0")
            .with_mod("modb", "1.0"),
    );
    let result = fixture.jar.invoke_method_with_args(
        "demo/Containers",
        "wrapperSemantics",
        "()Ljava/lang/String;",
        None,
        &[],
        &mut host,
    );
    assert!(
        matches!(
            &result,
            Err(horizon_native_java::NativeError::UnknownValueUsed { .. })
        ),
        "result={result:?}"
    );
    assert!(
        host.unknown_host_calls()
            .iter()
            .any(|(call, _)| call.contains("ModMetadata#getLicense")),
        "{:?}",
        host.unknown_host_calls()
    );
}

#[test]
fn populated_real_v1_metadata_uses_wrappers_and_rejects_iterator_remove() {
    let sources = sources();
    let sources = sources
        .iter()
        .map(|(name, text)| (name.as_str(), text.as_str()))
        .collect::<Vec<_>>();
    let fixture = javac_fixture::Fixture::build_with_mod_json(
        "metadata-populated",
        &sources,
        r#"{"id":"probe-fixture","version":"1.0","schemaVersion":1,"entrypoints":{"main":"demo.RealMetadata"},"authors":["Alice"],"contributors":["Bob"],"license":"MIT","provides":["alias"],"depends":{"dep":">=1"}}"#,
    );
    let mut host = fixture
        .jar
        .seed_host(StdHost::new().with_environment_type("SERVER"));
    let result = fixture.jar.invoke_method_with_args(
        "demo/Containers",
        "populated",
        "()Ljava/lang/String;",
        None,
        &[],
        &mut host,
    );
    assert!(
        matches!(&result, Ok(horizon_native_java::Value::Ref(Some(text))) if text == "1:1:1:1:1:AliceUUUUUUUUUU"),
        "{result:?}"
    );
    assert!(
        host.unknown_host_calls().is_empty(),
        "{:?}",
        host.unknown_host_calls()
    );
}

#[test]
fn a_jar_origin_paths_are_the_cached_singleton_list() {
    let sources = sources();
    let sources = sources
        .iter()
        .map(|(name, text)| (name.as_str(), text.as_str()))
        .collect::<Vec<_>>();
    let fixture = javac_fixture::Fixture::build_with_mod_json(
        "origin-paths",
        &sources,
        r#"{"id":"probe-fixture","version":"1.0","schemaVersion":1}"#,
    );
    let mut host = fixture.jar.seed_host(
        StdHost::new()
            .with_sandbox_paths()
            .with_environment_type("SERVER"),
    );
    let result = fixture.jar.invoke_method_with_args(
        "demo/Containers",
        "originPaths",
        "()Ljava/lang/String;",
        None,
        &[],
        &mut host,
    );
    assert!(
        matches!(&result, Ok(horizon_native_java::Value::Ref(Some(text))) if text == "java.util.Collections$SingletonList:true:true:[/horizon/mods/probe-fixture]"),
        "{result:?}"
    );
    assert!(
        host.unknown_host_calls().is_empty(),
        "{:?}",
        host.unknown_host_calls()
    );
}

#[test]
#[ignore = "requires the real Fabric Loader jar in FABRIC_LOADER_JAR"]
fn real_loader_api_fixture_preserves_all_dependency_kinds() {
    let jar = javac_fixture::required_real_jar(&["FABRIC_LOADER_JAR"]);
    let containers = sources()
        .into_iter()
        .find(|(name, _)| name == "demo/Containers.java")
        .unwrap();
    let fixture = javac_fixture::Fixture::build_with_real_classpath(
        "real-loader-api",
        &[(containers.0.as_str(), containers.1.as_str())],
        &jar,
        r#"{"id":"probe-fixture","version":"1.0","schemaVersion":1,"depends":{"a":">=1"},"recommends":{"b":">=1"},"suggests":{"c":">=1"},"conflicts":{"d":">=1"},"breaks":{"e":">=1"}}"#,
    );
    let mut host = fixture
        .jar
        .seed_host(StdHost::new().with_environment_type("SERVER"));
    let result = fixture.jar.invoke_method_with_args(
        "demo/Containers",
        "dependencyKinds",
        "()Ljava/lang/String;",
        None,
        &[],
        &mut host,
    );
    assert!(
        matches!(&result, Ok(horizon_native_java::Value::Ref(Some(text))) if text == "DEPENDS:a;RECOMMENDS:b;SUGGESTS:c;CONFLICTS:d;BREAKS:e;"),
        "{result:?}"
    );
}

#[test]
#[ignore = "requires the real Fabric Loader jar in FABRIC_LOADER_JAR"]
fn real_loader_dependency_version_accessors_are_exact_or_counted() {
    let jar = javac_fixture::required_real_jar(&["FABRIC_LOADER_JAR"]);
    let containers = sources()
        .into_iter()
        .find(|(name, _)| name == "demo/Containers.java")
        .unwrap();
    let fixture = javac_fixture::Fixture::build_with_real_classpath(
        "real-loader-dependency-accessors",
        &[(containers.0.as_str(), containers.1.as_str())],
        &jar,
        r#"{"id":"probe-fixture","version":"1.0","schemaVersion":1,"depends":{"a":">=1"},"recommends":{"b":">=1"},"suggests":{"c":">=1"},"conflicts":{"d":">=1"},"breaks":{"e":">=1"}}"#,
    );
    // Each accessor's answer is exact, or the accessor is counted. Since #705 a
    // counted reference answer is opaque, so the probe's `.size()` on it
    // refuses (`UnknownValueUsed`) naming that accessor; each accessor gets
    // its own probe so a refusal on the first cannot hide the second.
    for (method, real, accessor) in [
        (
            "dependencyAccessors",
            "DEPENDS:a:1:1;RECOMMENDS:b:1:1;SUGGESTS:c:1:1;CONFLICTS:d:1:1;BREAKS:e:1:1;",
            "ModDependency#getVersionRequirements()Ljava/util/Collection;",
        ),
        (
            "dependencyIntervals",
            "DEPENDS:a:1;RECOMMENDS:b:1;SUGGESTS:c:1;CONFLICTS:d:1;BREAKS:e:1;",
            "ModDependency#getVersionIntervals()Ljava/util/List;",
        ),
    ] {
        let mut host = fixture
            .jar
            .seed_host(StdHost::new().with_environment_type("SERVER"));
        let result = fixture.jar.invoke_method_with_args(
            "demo/Containers",
            method,
            "()Ljava/lang/String;",
            None,
            &[],
            &mut host,
        );
        if matches!(&result, Ok(horizon_native_java::Value::Ref(Some(text))) if text == real) {
            continue;
        }
        assert!(
            matches!(&result, Err(horizon_native_java::NativeError::UnknownValueUsed { call })
                if format!("{}#{}{}", call.owner, call.name, call.descriptor).ends_with(accessor)),
            "{method}: result={result:?}, unknown={:?}",
            host.unknown_host_calls()
        );
        assert!(
            host.unknown_host_calls()
                .iter()
                .any(|(call, _)| call.ends_with(accessor)),
            "{method}: result={result:?}, unknown={:?}",
            host.unknown_host_calls()
        );
    }
}

/// The loader and its mapping resolver are one object each (`==`, `equals`,
/// `IdentityHashMap`, host lists, `instanceof`); `getEnvironmentType()` is the
/// `EnvType` constant itself; `EnvType`'s constants are one object each in
/// declaration order (`name`, `ordinal`, `compareTo`, a `switch`, `values()`,
/// `valueOf`, `Collections.sort`, `TreeSet`, `Map.of`), and its class is
/// exact (`getClass`, its name and superclass, a `TreeSet` mixing it with a
/// `String` throwing `ClassCastException`); the payload type registries and
/// resource loaders are one per direction and per `PackType`; an entrypoint
/// container's provider is the mod's one container, and no entries is the
/// one empty list. Inside its own `onInitialize`, the entrypoint gets itself
/// back from `getEntrypoints("main", ModInitializer.class)` and from its
/// container's `getEntrypoint()` (`==`, `equals` both ways, `List.contains`,
/// `IdentityHashMap`), each call a new list. All as Java 25 answers, with
/// nothing counted.
#[test]
fn the_singletons_and_the_entrypoint_answer_as_java_25() {
    for method in [
        "loader",
        "envType",
        "envClass",
        "payloads",
        "resources",
        "entrypoints",
        "invokeAll",
        "invokeWrong",
        "invokeFailure",
        "invokeFailureSuppressed",
    ] {
        let (text, unknown) = run(method, method);
        assert_eq!(text, expected(method), "{method}: {unknown:?}");
        assert_eq!(unknown, Vec::<(String, usize)>::new(), "{method}");
    }
    // What `onInitialize` printed of itself.
    let (_, unknown, printed) = run_with_output("entrypoint-self", "envType");
    assert_eq!(
        printed.trim_end(),
        format!("entrypointSelf={}", expected("entrypointSelf")),
        "{unknown:?}"
    );
    assert_eq!(unknown, Vec::<(String, usize)>::new());
}

#[test]
fn constructor_failures_keep_the_loader_exception_chain() {
    let sources = sources();
    let sources = sources
        .iter()
        .map(|(name, text)| (name.as_str(), text.as_str()))
        .collect::<Vec<_>>();
    let fixture = javac_fixture::Fixture::build_with_mod_json(
        "constructor-failure",
        &sources,
        r#"{"id":"probe-fixture","version":"1.0","entrypoints":{"main":["demo.Throwing","demo.Good"]}}"#,
    );
    let mut host = fixture.jar.seed_host(
        StdHost::new()
            .with_property("line.separator", "\n")
            .with_environment_type("SERVER"),
    );
    assert!(
        fixture
            .jar
            .execute("demo/Throwing", None, "main", &mut host)
            .is_err()
    );
    fixture
        .jar
        .execute("demo/Good", None, "main", &mut host)
        .unwrap();
    assert_eq!(
        fixture.text_on(&mut host, "invokeConstructorFailure"),
        expected("invokeConstructorFailure")
    );
}

#[test]
fn later_entrypoint_failures_are_suppressed_in_order() {
    let sources = sources();
    let sources = sources
        .iter()
        .map(|(name, text)| (name.as_str(), text.as_str()))
        .collect::<Vec<_>>();
    let fixture = javac_fixture::Fixture::build_with_mod_json(
        "suppressed-entrypoint-failures",
        &sources,
        r#"{"id":"probe-fixture","version":"1.0","entrypoints":{"main":["demo.Probe","demo.Probe"]}}"#,
    );
    let mut host = fixture.jar.seed_host(
        StdHost::new()
            .with_property("line.separator", "\n")
            .with_environment_type("SERVER"),
    );
    // Every declaration runs, each on an instance of its own, as an embedder runs them.
    for entry in fixture.jar.discover_entrypoints("main") {
        fixture
            .jar
            .execute(&entry.class, entry.method.as_deref(), "main", &mut host)
            .unwrap();
    }
    assert_eq!(
        fixture.text_on(&mut host, "invokeFailureSuppressed"),
        "RuntimeException:Could not execute entrypoint stage 'main' due to errors, provided by 'probe-fixture' at 'demo.Probe'!:IllegalStateException:2:1:RuntimeException:Could not execute entrypoint stage 'main' due to errors, provided by 'probe-fixture' at 'demo.Probe'!:IllegalStateException"
    );
}

/// Fabric keeps duplicate declarations as separate storage entries. Both are
/// visited in declaration order, so one failing consumer still runs twice and
/// the first wrapped failure is thrown after the loop.
#[test]
fn duplicate_entrypoint_rows_are_invoked_and_failures_continue() {
    let sources = sources();
    let sources = sources
        .iter()
        .map(|(name, text)| (name.as_str(), text.as_str()))
        .collect::<Vec<_>>();
    let fixture = javac_fixture::Fixture::build_with_mod_json(
        "duplicate-entrypoints",
        &sources,
        r#"{"id":"probe-fixture","version":"1.0","entrypoints":{"main":["demo.Probe","demo.Probe"]}}"#,
    );
    let mut host = fixture.jar.seed_host(
        StdHost::new()
            .with_property("line.separator", "\n")
            .with_environment_type("SERVER"),
    );
    // As an embedder does (and the loader's own `invokeEntrypoints`): every declaration runs,
    // each on an instance of its own.
    for entry in fixture.jar.discover_entrypoints("main") {
        fixture
            .jar
            .execute(&entry.class, entry.method.as_deref(), "main", &mut host)
            .unwrap();
    }
    let text = fixture.text_on(&mut host, "invokeFailure");
    assert_eq!(
        text,
        "RuntimeException:Could not execute entrypoint stage 'main' due to errors, provided by 'probe-fixture' at 'demo.Probe'!:IllegalStateException:2"
    );
    assert!(
        host.unknown_host_calls().is_empty(),
        "{:?}",
        host.unknown_host_calls()
    );
}

/// Another requested type is a new instance (`Object`) or Fabric's
/// `EntrypointException` (`Runnable`, which `demo.Probe` is not), and two
/// calls' containers are new objects: Java 25's answers, or counted, never a
/// silent answer from the run's own object or from equal keys.
#[test]
fn other_types_and_container_identity_are_java_25s_or_counted() {
    let (text, unknown) = run("other-types", "otherTypes");
    assert!(
        text == expected("otherTypes") || !unknown.is_empty(),
        "{text}"
    );
    // The two type checks are what was counted, not answered.
    assert!(
        unknown
            .iter()
            .any(|(counted, _)| counted
                .contains("net/fabricmc/loader/api/FabricLoader#getEntrypoints")),
        "{unknown:?}"
    );
}

/// A string spelled like an old marker (`fabric-loader`, `CLIENT`,
/// `SERVER`, `fabric-entrypoint/...`, ...) or like a handle's key is a
/// `String`: its class, hash, `instanceof`, `equals` both ways, `==` against
/// `EnvType.SERVER` and the loader's environment type, and `HashMap` keying
/// are `String`'s. (`SERVER` *was* `EnvType.SERVER` before this change.)
#[test]
fn no_string_spells_a_singleton() {
    let (text, unknown) = run("spelled", "spelled");
    assert_eq!(text, expected("spelled"), "{unknown:?}");
    // An old `word/rest` marker's `instanceof` against a loader type is
    // still read as a marker until #156 P17.
    assert!(
        unknown.iter().all(
            |(call, _)| call.ends_with("#<instanceof>(Ljava/lang/Object;)Z")
                || call.contains("ModMetadata#getLicense")
        ),
        "{unknown:?}"
    );
}

/// A `String` cast to `EnvType` or `FabricLoader` is a `ClassCastException`
/// on Java 25. Horizon's cast of text is still a counted pass until #156 P17;
/// whatever it answers, the string never drives the object it spells.
#[test]
fn a_string_cast_to_a_singleton_type_is_never_the_object() {
    let (text, unknown) = run("forged", "forged");
    if text != expected("forged") {
        assert!(!unknown.is_empty(), "{text}");
        for spelled in ["1", "SERVER"] {
            assert!(!text.contains(spelled), "{text} {unknown:?}");
        }
    }
}

#[test]
#[ignore = "requires the real Fabric Loader jar in FABRIC_LOADER_JAR"]
fn real_loader_v1_metadata_contract() {
    let loader_jar = javac_fixture::required_real_jar(&["FABRIC_LOADER_JAR"]);
    let source = include_str!("fixtures/fabric_runtime/demo/RealMetadata.java");
    let fixture = javac_fixture::Fixture::build_with_real_classpath(
        "real-loader-v1-metadata",
        &[("demo/RealMetadata.java", source)],
        std::path::Path::new(&loader_jar),
        r#"{"id":"probe-fixture","version":"1.0","schemaVersion":1,"authors":["Alice"],"contributors":["Bob"],"license":"MIT","provides":["alias"],"depends":{"zeta":">=1","alpha":">=1"},"recommends":{"middle":">=1"}}"#,
    );
    let mut host = fixture.jar.seed_host(
        StdHost::new()
            .with_environment_type("SERVER")
            .with_mod("probe-fixture", "1.0"),
    );
    fixture
        .jar
        .execute("demo.RealMetadata", None, "main", &mut host)
        .expect("real metadata entrypoint");
    let actual = match fixture
        .jar
        .invoke_method_with_args(
            "demo/RealMetadata",
            "inspect",
            "()Ljava/lang/String;",
            None,
            &[],
            &mut host,
        )
        .expect("real metadata probe")
    {
        horizon_native_java::Value::Ref(Some(text)) => text,
        other => panic!("unexpected real metadata answer: {other:?}"),
    };
    assert_eq!(
        actual,
        "java.util.Collections$UnmodifiableCollection|java.util.Collections$UnmodifiableCollection|java.util.Collections$UnmodifiableCollection|java.util.Collections$UnmodifiableCollection|java.util.Collections$UnmodifiableCollection|true|true|uoe:null|iter-uoe:null|DEPENDS,DEPENDS,RECOMMENDS,"
    );
    assert!(
        host.unknown_host_calls().is_empty(),
        "{:?}",
        host.unknown_host_calls()
    );
}

/// Each declaration's `getEntrypoints` object is the instance the loader built and ran for it,
/// also for a second, distinct class and for each of a class's duplicate declarations, and a
/// second call answers the same ones: Fabric Loader 0.19.5's `EntrypointStorage` (javap: a
/// `NewEntry` per declaration, its instance cached per requested type), probed by
/// `fixtures/fabric_runtime/demo/EntrySelves.java`. Before the #669 review a declaration after
/// the kind's first answered a stand-in `<class>#(1_000_000 + ordinal)` (a heap number, and an
/// object whose constructor never ran) instead of its own instance:
/// `3|truetrue|falsetrue|falsetrue|false`.
#[test]
fn every_entrypoint_declaration_answers_its_own_instance() {
    let sources = sources();
    let sources = sources
        .iter()
        .map(|(name, text)| (name.as_str(), text.as_str()))
        .collect::<Vec<_>>();
    let fixture = javac_fixture::Fixture::build_with_mod_json(
        "entrypoint-selves",
        &sources,
        r#"{"id":"probe-fixture","version":"1.0","entrypoints":{"main":["demo.EntrySelves$Second","demo.EntrySelves$Dup","demo.EntrySelves$Dup"]}}"#,
    );
    let mut host = fixture
        .jar
        .seed_host(StdHost::new().with_environment_type("SERVER"));
    for entry in fixture.jar.discover_entrypoints("main") {
        fixture
            .jar
            .execute(&entry.class, entry.method.as_deref(), "main", &mut host)
            .unwrap();
    }
    let text = fixture
        .jar
        .invoke_method_with_args(
            "demo/EntrySelves",
            "selves",
            "()Ljava/lang/String;",
            None,
            &[],
            &mut host,
        )
        .unwrap();
    assert_eq!(
        text,
        horizon_native_java::Value::Ref(Some("3|truetrue|truetrue|truetrue|false".into()))
    );
    assert!(
        host.unknown_host_calls().is_empty(),
        "{:?}",
        host.unknown_host_calls()
    );
}

/// An entry's constructor runs once, when its instance is first asked for: Fabric Loader's
/// `getEntrypoints` calls `NewEntry.getOrCreate` on every entry (javap of Loader 0.20.1's
/// `EntrypointStorage`), which runs the language adapter for an entry with no instance yet.
/// `[EntryOrder, EntryOrder]`: the first declaration's `onInitialize` asks `getEntrypoints`
/// before the second declaration has run, so the second is built right then, inside that call,
/// and the runner later calls `onInitialize` on that same instance without building another.
/// Fabric's order: `new0,init0,new1,saw2self,init1,saw2other`, two constructions. Before the
/// #669 re-review the second declaration was not built at the query (counted), and the runner
/// built it later.
#[test]
fn an_unbuilt_entrypoint_is_built_when_first_asked_for() {
    let sources = sources();
    let sources = sources
        .iter()
        .map(|(name, text)| (name.as_str(), text.as_str()))
        .collect::<Vec<_>>();
    let fixture = javac_fixture::Fixture::build_with_mod_json(
        "entrypoint-order",
        &sources,
        r#"{"id":"probe-fixture","version":"1.0","entrypoints":{"main":["demo.EntryOrder","demo.EntryOrder"]}}"#,
    );
    let mut host = fixture
        .jar
        .seed_host(StdHost::new().with_environment_type("SERVER"));
    for entry in fixture.jar.discover_entrypoints("main") {
        fixture
            .jar
            .execute(&entry.class, entry.method.as_deref(), "main", &mut host)
            .unwrap();
    }
    let log = fixture
        .jar
        .invoke_method_with_args(
            "demo/EntryOrder",
            "log",
            "()Ljava/lang/String;",
            None,
            &[],
            &mut host,
        )
        .unwrap();
    assert_eq!(
        log,
        horizon_native_java::Value::Ref(Some("new0,init0,new1,saw2self,init1,saw2other|2".into()))
    );
    assert!(
        host.unknown_host_calls().is_empty(),
        "{:?}",
        host.unknown_host_calls()
    );
}

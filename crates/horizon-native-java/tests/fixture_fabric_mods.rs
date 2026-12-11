//! `FabricLoader.getAllMods` and each container's own metadata
//! (`fabric_mods.rs`), on jars compiled with `javac`.
//!
//! The run: `alpha` is the running jar and bundles `gamma`, a nested jar it declares in its
//! `jars` (Fabric Loader 0.19.5 loads only declared nested jars);
//! `beta` is linked beside it. `alpha` declares a dependency on `absentdep`,
//! which nothing ships.
//!
//! Expected values:
//! * the metadata lines are what `fixtures/fabric_mods/demo/Describe.java`
//!   printed on JDK 25 (`jdk-25.0.5+8`) for the same three `fabric.mod.json`
//!   files, and for Fabric Loader 0.19.5's own and its bundled MixinExtras
//!   0.5.5's and `fabric-api-0.165.0+26.3`'s `fabric-api-base` module's,
//!   parsed by Fabric Loader 0.19.5's own `ModMetadataParser`;
//! * the order is Fabric Loader 0.19.5's: `ModResolver.findCompatibleSet`
//!   sorts the selected mods by `ModCandidateImpl::getId` (offset 841) and
//!   `getAllMods` is `Collections.unmodifiableList(mods)` in that order. The
//!   built-in containers are `java`, `minecraft`, `fabricloader`, `mixinextras`
//!   and the host's Fabric API ids.

#[path = "support/scratch.rs"]
mod scratch;

use horizon_native_java::{NativeJar, StdHost, Value};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::Command,
};
use zip::write::SimpleFileOptions;

const FIXTURE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/fabric_mods");

const ORACLE: &str = "\
alpha: type=fabric version=1.2.0+mc26.3 name=Alpha Mod description=[Does things] environment=SERVER authors=Ann<->,Bob<b@x.example> contributors= homepage=https://h.example issues=- license=[MIT] provides=[alpha_alias] options=OBJECT(size=2,a=BOOLEAN(false),has_b=true,badges=absent) modmenu=OBJECT(size=1,a=absent,has_b=false,badges=ARRAY(size=1,0=STRING(library),5=Index 5 out of bounds for length 1)) note=STRING(hi) count=NUMBER#3 nothing=NULL#5 containsNothing=true containsMissing=false
beta: type=fabric version=0.1 name=beta description=[] environment=UNIVERSAL authors= contributors= homepage=- issues=- license=[] provides=[] options=absent modmenu=absent note=absent count=absent nothing=absent containsNothing=false containsMissing=false
fabric-api-base: type=fabric version=2.0.6+fcdff87f5d name=Fabric API Base description=[Contains the essentials for Fabric API modules.] environment=UNIVERSAL authors=FabricMC<-> contributors= homepage=https://fabricmc.net issues=https://github.com/FabricMC/fabric/issues license=[Apache-2.0] provides=[] options=absent modmenu=absent note=absent count=absent nothing=absent containsNothing=false containsMissing=false
fabricloader: type=fabric version=0.19.5 name=Fabric Loader description=[The base mod loader.] environment=UNIVERSAL authors=FabricMC<-> contributors= homepage=https://fabricmc.net issues=https://github.com/FabricMC/fabric-loader/issues license=[Apache-2.0] provides=[] options=absent modmenu=absent note=absent count=absent nothing=absent containsNothing=false containsMissing=false
gamma: type=fabric version=2.0-beta.1 name=gamma description=[] environment=UNIVERSAL authors= contributors=Cy<-> homepage=- issues=- license=[MIT, Apache-2.0] provides=[] options=absent modmenu=absent note=absent count=absent nothing=absent containsNothing=false containsMissing=false
mixinextras: type=fabric version=0.5.5 name=MixinExtras description=[Companion library to Mixin with lots of features to improve the compatibility and concision of your mixins!] environment=UNIVERSAL authors=LlamaLad7<-> contributors= homepage=https://github.com/LlamaLad7/MixinExtras issues=- license=[MIT] provides=[com_github_llamalad7_mixinextras] options=absent modmenu=OBJECT(size=1,a=absent,has_b=false,badges=ARRAY(size=1,0=STRING(library),5=Index 5 out of bounds for length 1)) note=absent count=absent nothing=absent containsNothing=false containsMissing=false
";

struct Run {
    root: PathBuf,
    alpha: NativeJar,
    beta: NativeJar,
}

impl Drop for Run {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn files_under(root: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(root) else {
        return Vec::new();
    };
    entries
        .flat_map(|entry| {
            let path = entry.unwrap().path();
            if path.is_dir() {
                files_under(&path)
            } else {
                vec![path]
            }
        })
        .collect()
}

fn zip_bytes(entries: &[(String, Vec<u8>)]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, bytes) in entries {
        zip.start_file(name.as_str(), SimpleFileOptions::default())
            .unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn build(test: &str) -> Run {
    let root = scratch::unique_path(&format!(
        "horizon-native-java-fabric-mods-{test}-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&root);
    let fixture = Path::new(FIXTURE);
    let javac = std::env::var_os("JAVA_HOME")
        .map(|home| PathBuf::from(home).join("bin/javac"))
        .unwrap_or_else(|| "javac".into());
    let mut command = Command::new(javac);
    command
        .args(["--release", "21", "-d"])
        .arg(root.join("classes"));
    for source in files_under(&fixture.join("demo"))
        .into_iter()
        .chain(files_under(&fixture.join("stubs")))
    {
        command.arg(source);
    }
    assert!(
        command.status().unwrap().success(),
        "javac failed for {test}"
    );
    let json = |name: &str| fs::read(fixture.join(name)).unwrap();
    let gamma = zip_bytes(&[("fabric.mod.json".into(), json("gamma.json"))]);
    let mut alpha = vec![
        ("fabric.mod.json".to_owned(), json("alpha.json")),
        ("META-INF/jars/gamma.jar".to_owned(), gamma),
    ];
    let classes = root.join("classes");
    for class in files_under(&classes.join("demo")) {
        let entry = class.strip_prefix(&classes).unwrap().to_string_lossy();
        alpha.push((entry.replace('\\', "/"), fs::read(&class).unwrap()));
    }
    let alpha = NativeJar::from_bytes(&zip_bytes(&alpha)).unwrap();
    let beta = NativeJar::from_bytes(&zip_bytes(&[("fabric.mod.json".into(), json("beta.json"))]))
        .unwrap();
    Run { root, alpha, beta }
}

fn text(run: &Run, host: &mut StdHost, method: &str) -> String {
    match run
        .alpha
        .invoke_method_with_args(
            "demo/Probe",
            method,
            "()Ljava/lang/String;",
            None,
            &[],
            host,
        )
        .unwrap_or_else(|error| panic!("{method} failed: {error}"))
    {
        Value::Ref(Some(text)) => text,
        other => panic!("{method} did not return a string: {other:?}"),
    }
}

fn host(run: &Run, game_version: Option<&str>) -> StdHost {
    let mut seed = StdHost::new().with_environment_type("SERVER");
    if let Some(version) = game_version {
        seed = seed.with_game_version(version);
    }
    let mut host = run.alpha.seed_host(seed);
    host.link_jar("beta", &run.beta).unwrap();
    host
}

#[test]
fn all_mods_lists_the_runs_containers_in_mod_id_order() {
    let run = build("ids");
    let mut host = host(&run, Some("26.3"));
    assert_eq!(
        text(&run, &mut host, "ids"),
        "alpha,beta,fabric-api,fabric-api-base,fabric-command-api-v2,\
         fabric-lifecycle-events-v1,fabric-resource-loader-v0,fabric-resource-loader-v1,\
         fabricloader,gamma,java,\
         minecraft,mixinextras"
    );
    assert_eq!(
        host.unknown_host_call_count(),
        0,
        "{:?}",
        host.unknown_host_calls()
    );
}

/// `fabric-resource-loader-v0` is a module Fabric API 26.3 still ships (deprecated), so the
/// host answers it as a loaded mod, with the metadata of the v0 jar bundled in
/// `fabric-api-0.165.0+26.3`.
#[test]
fn fabric_resource_loader_v0_is_loaded_with_its_bundled_metadata() {
    let run = build("frl-v0");
    let mut host = host(&run, Some("26.3"));
    assert_eq!(
        text(&run, &mut host, "resourceLoaderV0"),
        "true,3.3.27+4fc5413f5d,Fabric Resource Loader (v0),true"
    );
    assert_eq!(
        host.unknown_host_call_count(),
        0,
        "{:?}",
        host.unknown_host_calls()
    );
}

#[test]
fn each_container_answers_from_its_own_fabric_mod_json() {
    let run = build("describe");
    let mut host = host(&run, Some("26.3"));
    assert_eq!(text(&run, &mut host, "describe"), ORACLE);
    assert_eq!(
        host.unknown_host_call_count(),
        0,
        "{:?}",
        host.unknown_host_calls()
    );
}

#[test]
fn builtin_containers_answer_only_what_is_known() {
    let run = build("builtins");
    let mut host = host(&run, Some("26.3"));
    // Java's vendor-dependent name is unknown. Appending it makes the
    // builder opaque; the chained append then refuses instead of using "null".
    let error = run
        .alpha
        .invoke_method(
            "demo/Probe",
            "builtins",
            "()Ljava/lang/String;",
            None,
            &mut host,
        )
        .unwrap_err();
    assert!(matches!(
        error,
        horizon_native_java::NativeError::UnknownValueUsed { .. }
    ));
    assert!(host.unknown_host_calls().iter().any(|(call, _)| call
        == "net/fabricmc/loader/api/metadata/ModMetadata#getName()Ljava/lang/String;"));
}

/// What `IdentityOracle` printed on Java 25 (Temurin 25.0.5) for
/// `Identity.facts`/`Identity.spelled` (`fixtures/fabric_mods/demo/Identity.java`)
/// over Fabric Loader 0.19.5's own objects: `alpha.json` and `beta.json` parsed
/// by its `ModMetadataParser`, each built into a `ModContainerImpl` through
/// `ModCandidateImpl.createPlain` over `/horizon/mods/<id>`, and the same
/// container passed twice for two `getModContainer("alpha")` calls (the
/// loader's `getModContainer` is `modMap.get(id)`). Two runs printed the same.
const IDENTITY_ORACLE: &str = "alpha 1.2.0+mc26.3|truetruefalsetrue|truetruefalsetrue|truetruetruetruetruetrue|truetruetruetrue|/horizon/mods/alphatruetruefalsePATHtrue|truetrue1truetrue";
const SPELLED_ORACLE: &str = "falsefalsefalsefalsefalsefalsefalsefalsefalsemod-container/alpha/1.2.0+mc26.3,falsefalsefalsefalsefalsefalsefalsefalsefalsemetadata/alpha/1.2.0+mc26.3,falsefalsefalsefalsefalsefalsefalsefalsefalsemod-origin/path/alpha,falsefalsefalsefalsefalsefalsefalsefalsefalsefabric-person/alpha/authors/0,falsefalsefalsefalsefalsefalsefalsefalsefalsefabric-contact/alpha/contact,falsefalsefalsefalsefalsefalsefalsefalsefalsefabric-cv/alpha/custom/note,falsefalsefalsefalsefalsefalsefalsefalsefalsehfmc:ralpha,r1.2.0+mc26.3,falsefalsefalsefalsefalsefalsefalsefalsefalsehfmm:ralpha,Stringtrue1212236811,Stringtrue-227892216,2s";

/// Fabric Loader's objects are one object per container (`host_fabric_loader.rs`):
/// two `getModContainer` calls and `getAllMods` hand out the same container,
/// whose metadata, origin, people, contacts and custom values are its own;
/// `ModContainerImpl.toString` is `id version`; `equals` is identity; and no
/// string spelled like the old markers (or a handle's text) is one.
#[test]
fn the_loaders_objects_keep_their_identity_text_and_types() {
    let run = build("identity");
    let mut host = host(&run, Some("26.3"));
    assert_eq!(text(&run, &mut host, "identity"), IDENTITY_ORACLE);
    assert_eq!(text(&run, &mut host, "spelled"), SPELLED_ORACLE);
    // The old markers are `word/rest` text, whose `instanceof` against a
    // loader type `is_plain_string` still counts until #156 P17.
    assert!(
        host.unknown_host_calls()
            .iter()
            .all(|(call, _)| call.ends_with("#<instanceof>(Ljava/lang/Object;)Z")),
        "{:?}",
        host.unknown_host_calls()
    );
}

/// What only a JVM knows is counted, never answered: a container's identity
/// hash (Java 25 printed `431687835`), its metadata's `Object.toString`
/// (`net.fabricmc.loader.impl.metadata.V1ModMetadata@4563e9ab`) and the container's implementation class (`class net.fabricmc.loader.impl.ModContainerImpl`).
#[test]
fn identity_hashes_object_text_and_classes_are_counted() {
    let run = build("identity-counted");
    for (method, call) in [
        ("containerHash", "#hashCode()I"),
        ("metadataText", "#toString()Ljava/lang/String;"),
        ("containerClass", "#getClass()Ljava/lang/Class;"),
    ] {
        let mut host = host(&run, Some("26.3"));
        let result = run.alpha.invoke_method(
            "demo/Probe",
            method,
            "()Ljava/lang/String;",
            None,
            &mut host,
        );
        match method {
            "metadataText" => assert!(
                matches!(
                    result,
                    Err(horizon_native_java::NativeError::UnknownValueUsed { .. })
                ),
                "{result:?}"
            ),
            "containerClass" => assert!(
                matches!(result, Ok(Value::Host(ref handle)) if handle.kind() == horizon_native_java::HostKind::UnknownValue),
                "{result:?}"
            ),
            _ => assert!(matches!(result, Ok(Value::Ref(Some(_)))), "{result:?}"),
        }
        assert!(
            host.unknown_host_calls()
                .iter()
                .any(|(counted, _)| counted.ends_with(call)),
            "{method}: {:?}",
            host.unknown_host_calls()
        );
    }
}

/// What `IdentityOracle` printed on Java 25 for `Identity.shared` and
/// `Identity.sharedSets`, on the same real objects plus the built-ins'
/// `BuiltinModMetadata.Builder` metadata (`minecraft` named, neither given a
/// contact, as `MinecraftGameProvider` builds them). Two runs printed the same.
const SHARED_ORACLE: &str = "truetruefalsefalsefalsefalsetruetruetruefalse|truetruetruetruetruetruetruefalsefalsefalsefalse|truetruetruefalsetruefalseBOOLEANNULL|true0falsetrue";
const SHARED_SETS_ORACLE: &str = "1,2,IAEIAE,x";

/// Objects Fabric Loader 0.19.5 shares across mods are one object here too:
/// `ContactInformation.EMPTY` (beta's metadata, a string author, both
/// built-ins, the static field) and `CustomValueImpl`'s `true`/`false`/`null`
/// constants (two mods' and an array's), while a contact or value with its own
/// JSON stays its own. `==`, `equals` and host lists answer as Java 25 does,
/// with nothing counted; hash-based and identity collections answer as Java
/// 25 does or count what needs an identity hash.
#[test]
fn shared_contacts_and_constant_custom_values_are_one_object() {
    let run = build("shared");
    let mut host = host(&run, Some("26.3"));
    assert_eq!(text(&run, &mut host, "shared"), SHARED_ORACLE);
    assert_eq!(host.unknown_host_calls(), Vec::<(String, usize)>::new());
    let mut host = self::host(&run, Some("26.3"));
    let result = run.alpha.invoke_method(
        "demo/Probe",
        "sharedSets",
        "()Ljava/lang/String;",
        None,
        &mut host,
    );
    match result {
        Ok(Value::Ref(Some(text))) => {
            assert!(text == SHARED_SETS_ORACLE || !host.unknown_host_calls().is_empty())
        }
        Err(horizon_native_java::NativeError::UnknownValueUsed { .. }) => {
            assert!(!host.unknown_host_calls().is_empty())
        }
        other => panic!("{other:?}"),
    }
}

/// `getModContainer(id)` is `modMap.get(id)` and `isModLoaded(id)`
/// `modMap.containsKey(id)` (Fabric Loader 0.19.5 bytecode), over the
/// containers `getAllMods` lists: every listed id finds that same container
/// and is loaded, including the Fabric API modules Horizon reports; an id
/// nothing provides is absent.
#[test]
fn get_mod_container_finds_every_listed_container() {
    let run = build("agree");
    let mut host = host(&run, Some("26.3"));
    let answer = text(&run, &mut host, "containersAgree");
    let (listed, absent) = answer.rsplit_once(',').unwrap();
    assert_eq!(absent, "false");
    let ids = listed
        .split(',')
        .map(|entry| {
            let (id, found) = entry.split_once('=').unwrap();
            assert_eq!(found, "truetrue", "{id}");
            id
        })
        .collect::<Vec<_>>();
    assert!(
        ids.contains(&"fabric-api") && ids.contains(&"mixinextras"),
        "{ids:?}"
    );
}

#[test]
fn all_mods_is_the_loader_owned_unmodifiable_wrapper() {
    let run = build("all-mods-collection");
    let mut host = host(&run, Some("26.3"));
    assert_eq!(
        text(&run, &mut host, "allModsCollection"),
        "java.util.Collections$UnmodifiableRandomAccessList,same=false,unmodifiable"
    );
    assert_eq!(
        host.unknown_host_call_count(),
        0,
        "{:?}",
        host.unknown_host_calls()
    );
}

#[test]
fn unseeded_minecraft_version_is_independently_counted() {
    let run = build("unseeded-version");
    let mut host = host(&run, None);
    assert_eq!(text(&run, &mut host, "unseededVersion"), "version-read");
    assert_eq!(host.unknown_host_calls(), vec![("net/fabricmc/loader/api/metadata/ModMetadata#getVersion()Lnet/fabricmc/loader/api/Version;".into(), 1)]);
}

//! Farmer's Delight's own `ModItems.<clinit>` building the skillet's attribute list with its own
//! `SkilletItem.createAttributes`, in a real Fabric launch: the mod's jar, the released shims, the
//! bridge and the production `FabricClassLoader`. No class of the mod is copied or stood in for.
//!
//! The mod gives the list to `Item.Properties.attributes`. In addition to checking its registration,
//! two hooks in this file's parent, which only test builds have, watch that one call chain:
//! [`building`] sets the session's counted number flag before the first amount is made, and
//! [`built`] keeps the list. Neither changes a value or an answer.
//!
//! A second test launches SuperMartijn642's Core Lib beside the same mods. Its `ItemMixin` wraps
//! the call in `Item.<init>` that hands an item's components over, and lets it run for every item
//! but those of its own two classes. The skillet is neither, so the same three entries are due.
//!
//! Ignored, never skipped: run one with `--ignored --exact` and its whole name, and a missing input
//! fails it. The Core Lib test starts its JVM in a process of its own, so a run of both is sound
//! too; what its child printed is in its failure. A failure starts with what it means:
//! - `INPUT`: a jar or a variable is missing, or is not the reviewed one;
//! - `NOT SELECTED`: the launch did not select Core Lib's Mixin as reviewed, so nothing is shown;
//! - `NOT REACHED`: the mod did not get as far as the call, so nothing is shown either way;
//! - `DECLINED`: the call ran and the models gave no known list. That is not a wrong value;
//! - `WRONG`: a known list, but not the three entries the mod's code gives.
use super::*;
use crate::embed;
use crate::vm::{Vm, VmConfig};
use horizon_native_java::GameMixins;
use jni::objects::{GlobalRef, JByteArray, JClass, JObject, JObjectArray, JString, JValue};
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;

const SKILLET: &str = "vectorwing.farmersdelight.common.item.SkilletItem";
const MOD_ITEMS: &str = "vectorwing.farmersdelight.common.registry.ModItems";
/// The class files of `FarmersDelight-26.3-3.6.30+refabricated.jar` whose bytecode was read.
const CLASSES: [(&str, &str); 2] = [
    (
        SKILLET,
        "4db3b7f09ac2812b95d81a85c8f0b140958a44d621da3174ef419fbfbea5f46d",
    ),
    (
        MOD_ITEMS,
        "fa839c55a00686d97fababab76bcad6e403659929373e6f98b4c7855947e0796",
    ),
];
/// The released Fabric `shims.jar`.
const SHIMS: &str = "075a1a68fbab9ff9d91768a8f888fb1678f91b28c1dff5d7ee96682fa65c86fd";

/// `supermartijn642corelib-1.1.27-fabric-mc26.3.jar`.
const CORE_LIB: &str = "3d5d9357789af422efb44940d24c4943867dd1bbd8c427dc88d85c346624ce8b";
const CORE_LIB_MIXIN: &str = "com/supermartijn642/core/mixin/ItemMixin";
/// Its `ItemMixin`, the digest `horizon_native_java`'s `item_fuel::OWN_ITEMS_ONLY` pins, and the
/// config plugin that decides whether it applies.
const CORE_LIB_CLASSES: [(&str, &str); 2] = [
    (
        "com.supermartijn642.core.mixin.ItemMixin",
        "e39c3de7eb7275d3fa9d19aef317e01db709dba48c29c2deb83e0f8cf91a9b72",
    ),
    (
        "com.supermartijn642.core.mixin.CoreLibMixinPlugin",
        "e5679f5975702d94b2046d5d6915f554e2c9b771ed18e12fa512b2646fe6c9c6",
    ),
];
/// Set in the process that the Core Lib test starts for its JVM.
const CHILD: &str = "DECAF_SKILLET_CORE_LIB_CHILD";

/// What the hooks saw of `ModItems.<clinit>` calling `SkilletItem.createAttributes`.
#[derive(Default)]
struct Seen {
    /// For each `builder()` answered there, whether a counted number was already answered.
    began: Vec<bool>,
    /// For each of them, whether [`CORE_LIB_MIXIN`] was selected for `Item` by then.
    core_lib: Vec<bool>,
    lists: Vec<GlobalRef>,
}

/// `None` unless the test below is launching the mod. Never held over a call into Java.
static SEEN: Mutex<Option<Seen>> = Mutex::new(None);

fn armed() -> bool {
    SEEN.lock().unwrap().is_some()
}

/// `ItemAttributeModifiers.builder()` is about to be answered. For the skillet's, every amount
/// comes after a counted number from here on, whatever the launch had counted.
fn building(env: &mut JNIEnv) -> Result<(), Fail> {
    if !armed() || !called_by_mod_items(env)? {
        return Ok(());
    }
    let (already, core_lib) = retrying(env, |state, _| {
        let host = state.backend.host();
        let already = host.is_counted_numeric_answered();
        host.mark_counted_numeric_for_test();
        Ok((already, core_lib_selected(host)))
    })?;
    if let Some(seen) = SEEN.lock().unwrap().as_mut() {
        seen.began.push(already);
        seen.core_lib.push(core_lib);
    }
    Ok(())
}

/// `Builder.build()` made `list`.
fn built(env: &mut JNIEnv, list: &JObject) -> Result<(), Fail> {
    if !armed() || !called_by_mod_items(env)? {
        return Ok(());
    }
    let list = env.new_global_ref(list)?;
    if let Some(seen) = SEEN.lock().unwrap().as_mut() {
        seen.lists.push(list);
    }
    Ok(())
}

/// Whether the Java stack has `ModItems.<clinit>` calling `SkilletItem.createAttributes` directly.
fn called_by_mod_items(env: &mut JNIEnv) -> Result<bool, Fail> {
    let thrown = env.new_object("java/lang/Throwable", "()V", &[])?;
    let trace = env
        .call_method(
            &thrown,
            "getStackTrace",
            "()[Ljava/lang/StackTraceElement;",
            &[],
        )?
        .l()?;
    let trace = JObjectArray::from(trace);
    let mut inner_is_skillet = false;
    for index in 0..env.get_array_length(&trace)? {
        let (class, method) = env.with_local_frame(8, |env| {
            let frame = env.get_object_array_element(&trace, index)?;
            let mut read = |name: &str| -> Result<String, Fail> {
                let text = env
                    .call_method(&frame, name, "()Ljava/lang/String;", &[])?
                    .l()?;
                Ok(String::from(env.get_string(&JString::from(text))?))
            };
            Ok::<_, Fail>((read("getClassName")?, read("getMethodName")?))
        })?;
        if inner_is_skillet && class == MOD_ITEMS && method == "<clinit>" {
            return Ok(true);
        }
        inner_is_skillet = class == SKILLET && method == "createAttributes";
    }
    Ok(false)
}

fn variable(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("INPUT: {name} is not set"))
}

fn jar(name: &str) -> PathBuf {
    let path = variable(name);
    std::fs::canonicalize(&path).unwrap_or_else(|why| panic!("INPUT: {name}={path}: {why}"))
}

fn check_classes(jar: &Path, classes: &[(&str, &str)]) {
    let file = std::fs::File::open(jar).unwrap();
    let mut zip =
        zip::ZipArchive::new(file).unwrap_or_else(|why| panic!("INPUT: {}: {why}", jar.display()));
    for &(class, digest) in classes {
        let mut bytes = Vec::new();
        zip.by_name(&format!("{}.class", class.replace('.', "/")))
            .unwrap_or_else(|why| panic!("INPUT: {class}: {why}"))
            .read_to_end(&mut bytes)
            .unwrap();
        let found = format!("{:x}", Sha256::digest(&bytes));
        assert_eq!(found, digest, "INPUT: {class} is not the reviewed class");
    }
}

fn check_file(path: &Path, digest: &str) {
    let mut file =
        std::fs::File::open(path).unwrap_or_else(|why| panic!("INPUT: {}: {why}", path.display()));
    let mut hash = Sha256::new();
    std::io::copy(&mut file, &mut hash).unwrap();
    let found = format!("{:x}", hash.finalize());
    assert_eq!(
        found,
        digest,
        "INPUT: {} is not the release",
        path.display()
    );
}

/// Whether the host's selection has [`CORE_LIB_MIXIN`] on `Item`, and misses none there.
fn core_lib_selected(host: &StdHost) -> bool {
    matches!(host.game_mixins(), GameMixins::Selected(selection)
        if selection.complete(ITEM)
            && selection.on(ITEM).iter().any(|m| m.summary.mixin == CORE_LIB_MIXIN))
}

/// The digest of the class file the session's loader has for `class`. It defines nothing.
fn loader_sha256(env: &mut JNIEnv, class: &str) -> String {
    let mut read = || -> jni::errors::Result<Option<Vec<u8>>> {
        let loader = env
            .get_static_field("decaf/rt/Driver", "loader", "Ldecaf/rt/ModClassLoader;")?
            .l()?;
        let name = env.new_string(format!("{}.class", class.replace('.', "/")))?;
        let url = env
            .call_method(
                &loader,
                "findResource",
                "(Ljava/lang/String;)Ljava/net/URL;",
                &[JValue::Object(&name)],
            )?
            .l()?;
        if url.is_null() {
            return Ok(None);
        }
        let stream = env
            .call_method(
                &loader,
                "openResource",
                "(Ljava/net/URL;)Ljava/io/InputStream;",
                &[JValue::Object(&url)],
            )?
            .l()?;
        let bytes = env.call_method(&stream, "readAllBytes", "()[B", &[])?.l()?;
        env.call_method(&stream, "close", "()V", &[])?;
        Ok(Some(env.convert_byte_array(JByteArray::from(bytes))?))
    };
    match read() {
        Ok(Some(bytes)) => format!("{:x}", Sha256::digest(&bytes)),
        Ok(None) => panic!("NOT SELECTED: the loader has no {class}"),
        Err(why) => panic!("NOT SELECTED: {class}: {why}: {}", crate::java_error(env)),
    }
}

/// The launch gives Mixin the reviewed `ItemMixin`, Mixin selected it for `Item`, and the host
/// knew that when the skillet's list was begun.
fn check_core_lib_selected(env: &mut JNIEnv, seen: &Seen) {
    for (class, digest) in CORE_LIB_CLASSES {
        let found = loader_sha256(env, class);
        assert_eq!(found, digest, "NOT SELECTED: the loader's {class}");
    }
    let refusal = block_entities::selection_refusal(env);
    assert_eq!(refusal, None, "NOT SELECTED: the selection is not whole");
    with(|state| {
        let host = state.backend.host();
        let GameMixins::Selected(selection) = host.game_mixins() else {
            panic!("NOT SELECTED: the host has no selection");
        };
        // The weaver's own list, then the host's reading of it.
        let rows: Vec<_> = selection
            .rows()
            .filter(|row| row.mixin == CORE_LIB_MIXIN)
            .collect();
        eprintln!("Core Lib's ItemMixin as the weaver lists it: {rows:?}");
        assert_eq!(rows.len(), 1, "NOT SELECTED: {rows:?}");
        assert_eq!(rows[0].targets, [ITEM], "NOT SELECTED: its targets");
        assert!(
            selection.unlisted().is_empty(),
            "NOT SELECTED: the host's selection misses {:?}",
            selection.unlisted()
        );
        assert!(core_lib_selected(host), "NOT SELECTED: not on Item");
    });
    // None at all is for `check` to report.
    assert!(
        seen.core_lib.iter().all(|selected| *selected),
        "NOT SELECTED: not yet when the skillet's list was begun"
    );
}

/// What the host can say of why it gave the skillet's declaration no modifiers. The first member
/// and Mixin its gate refused is on stderr, in a `game mixin gate` line.
fn why_withheld(host: &StdHost) -> String {
    let GameMixins::Selected(selection) = host.game_mixins() else {
        return format!("no selection: {:?}", host.game_mixins());
    };
    let constructor: Vec<_> = selection
        .on(ITEM)
        .iter()
        .flat_map(|m| {
            let s = &*m.summary;
            s.members
                .iter()
                .filter(|member| member.selectors.iter().any(|at| at.may_select("<init>")))
                .map(move |member| (&s.mixin, &member.role, &member.name))
        })
        .collect();
    let opaque: Vec<_> = selection
        .on(ITEM)
        .iter()
        .filter_map(|m| Some((&m.summary.mixin, m.summary.opaque.as_ref()?)))
        .collect();
    format!(
        "component type known {}, selection on Item whole {}, unlisted {:?}, \
         handlers in Item.<init> {constructor:?}, unread Mixins on Item {opaque:?}",
        host.item_attribute_type_known(),
        selection.complete(ITEM),
        selection.unlisted(),
    )
}

/// `name` as the session's loader defined it.
fn mod_class<'l>(env: &mut JNIEnv<'l>, name: &str) -> JClass<'l> {
    let loader = env
        .get_static_field("decaf/rt/Driver", "loader", "Ldecaf/rt/ModClassLoader;")
        .unwrap()
        .l()
        .unwrap();
    let production = env
        .is_instance_of(&loader, "decaf/rt/fabric/FabricClassLoader")
        .unwrap();
    assert!(production, "the session does not use FabricClassLoader");
    let text = env.new_string(name).unwrap();
    let class = env
        .call_method(
            &loader,
            "loadClass",
            "(Ljava/lang/String;)Ljava/lang/Class;",
            &[JValue::Object(&text)],
        )
        .and_then(|class| class.l())
        .unwrap_or_else(|_| panic!("{name} does not load: {}", crate::java_error(env)));
    let own = env
        .call_method(&class, "getClassLoader", "()Ljava/lang/ClassLoader;", &[])
        .unwrap()
        .l()
        .unwrap();
    assert!(
        env.is_same_object(&own, &loader).unwrap(),
        "{name} is not the session loader's"
    );
    class.into()
}

/// A static of the shims, by the getter the loader gives a mod's read of it.
fn shim_static<'l>(env: &mut JNIEnv<'l>, owner: &str, field: &str, ty: &str) -> JObject<'l> {
    env.call_static_method(owner, format!("$decaf$get${field}"), format!("(){ty}"), &[])
        .and_then(|value| value.l())
        .unwrap_or_else(|_| panic!("{owner}.{field}: {}", crate::java_error(env)))
}

/// Each amount in the list's own fields, and whether the models know where it came from.
fn amounts(env: &mut JNIEnv, list: &JObject) -> Result<Vec<(f64, bool)>, Fail> {
    with(|state| {
        let entries = env.get_field(list, "modifiers", "Ljava/util/List;")?.l()?;
        let size = env.call_method(&entries, "size", "()I", &[])?.i()?;
        let mut found = Vec::new();
        for index in 0..size {
            let entry = env
                .call_method(
                    &entries,
                    "get",
                    "(I)Ljava/lang/Object;",
                    &[JValue::Int(index)],
                )?
                .l()?;
            let modifier = env.get_field(&entry, "modifier", MODIFIER_DESC)?.l()?;
            let known = state
                .made_record(env, &modifier, MODIFIER, kind::MODIFIER)?
                .is_some_and(|id| state.handles.known_numbers(id));
            found.push((env.get_field(&modifier, "amount", "D")?.d()?, known));
        }
        Ok(found)
    })
}

/// Which condition of `State::known_attribute_list` does not hold for `list`.
fn why_unknown(env: &mut JNIEnv, list: &JObject) -> String {
    let session = with(|state| {
        Ok::<_, Fail>(format!(
            "pinned surface {}, item value surface {}, selection refusal {:?}, Mixin target {}, \
             every add shown {}",
            state.pinned_fabric_surface(),
            state.item_value_surface(env)?,
            block_entities::selection_refusal(env),
            state.mixin_targeted(env, &ATTRIBUTE_LIST_CLASSES)?,
            state
                .made_record(env, list, IAM, kind::IAM)?
                .is_some_and(|id| state.handles.known_numbers(id)),
        ))
    });
    format!("{session:?}; (amount, known) {:?}", amounts(env, list))
}

#[test]
#[ignore = "requires the Farmer's Delight and Fabric API jars, the released shims and the resolver"]
fn farmers_delights_own_skillet_attributes_are_known() {
    launch(None);
}

#[test]
#[ignore = "requires Core Lib 1.1.27's jar and what the test without it requires"]
fn the_skillets_attributes_are_known_beside_core_libs_item_mixin() {
    if std::env::var_os(CHILD).is_none() {
        // One process makes one JVM, and the test above may be run in this one.
        let name = format!(
            "{}::the_skillets_attributes_are_known_beside_core_libs_item_mixin",
            module_path!().split_once("::").unwrap().1
        );
        let output = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", &name, "--ignored", "--nocapture"])
            .env(CHILD, "1")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            output.status.success() && stdout.contains("1 passed"),
            "{stdout}\n{stderr}"
        );
        eprintln!("{stderr}");
        return;
    }
    launch(Some(jar("DECAF_CORE_LIB_JAR")));
}

/// Launch the mods, with Core Lib's jar when there is one, and check the skillet.
fn launch(core_lib: Option<PathBuf>) {
    let farmers_delight = jar("DECAF_FARMERS_DELIGHT_JAR");
    let fabric_api = jar("DECAF_FABRIC_API_JAR");
    let shims = variable("DECAF_MODMETA_SHIMS");
    let release = format!("{shims}/shims.jar");
    check_classes(&farmers_delight, &CLASSES);
    check_file(Path::new(&release), SHIMS);
    if let Some(core_lib) = &core_lib {
        check_file(core_lib, CORE_LIB);
        check_classes(core_lib, &CORE_LIB_CLASSES);
    }
    let resolver = variable("DECAF_FABRIC_RESOLVER_CP");
    // The release's shims in the place of the build's, behind Decaf's own classes.
    let cp = variable("DECAF_FABRIC_CP")
        .split(':')
        .filter(|path| !path.is_empty())
        .map(|path| {
            if path.ends_with("shims-fabric.jar") {
                release.clone()
            } else {
                path.to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join(":");
    assert!(
        cp.split(':').any(|path| path == release),
        "INPUT: DECAF_FABRIC_CP has no shims-fabric.jar"
    );
    let with_core_lib = core_lib.is_some();
    let jars: Vec<String> = [fabric_api, farmers_delight]
        .into_iter()
        .chain(core_lib)
        .map(|path| path.into_os_string().into_string().unwrap())
        .collect();
    let facts = format!("{shims}/facts.txt");
    let launch = embed::FabricLaunch {
        jars: &jars,
        kind: "fabric",
        facts: &facts,
        resolver: &resolver,
        game_version: Some("26.3"),
    };

    let vm = Vm::create(&VmConfig::from_env(&cp).unwrap()).unwrap();
    let mut attachment = vm.attach().unwrap();
    // SAFETY: the environment is this attached thread's, used only while it stays attached.
    let mut env = unsafe { attachment.raw_env() };
    let selection = embed::select_fabric(&mut env, &launch).unwrap();
    attachment.detach().unwrap();
    let prepared = embed::prepare_fabric(&launch, selection).unwrap();
    let mut attachment = vm.attach().unwrap();
    // SAFETY: as above.
    let mut env = unsafe { attachment.raw_env() };

    *SEEN.lock().unwrap() = Some(Seen::default());
    OBSERVER.set(Some(|env, list| match list {
        Some(list) => built(env, list),
        None => building(env),
    }));
    let started = embed::start_prepared(&mut env, prepared, launch.facts);
    OBSERVER.set(None);
    let seen = SEEN.lock().unwrap().take().unwrap();
    let (start, mut session) = started.unwrap();
    // The mod's start need not be whole: only the one call chain is asked about.
    eprintln!(
        "{} entrypoints ran; failed: {:#?}",
        start.ran, start.failures
    );
    if with_core_lib {
        check_core_lib_selected(&mut env, &seen);
    }
    check(&mut env, &seen, &start.failures);
    // Its references go before the VM does.
    drop(seen);
    session.close(&mut env);
    attachment.detach().unwrap();
    // SAFETY: the session has closed and the thread has detached.
    unsafe { vm.destroy() }.unwrap();
}

fn check(env: &mut JNIEnv, seen: &Seen, failures: &[String]) {
    if seen.began.is_empty() {
        let counted: Vec<String> = with(|state| state.unknown_calls())
            .into_iter()
            .map(|(call, _)| call)
            .filter(|call| {
                ["/ItemAttributeModifiers#", "/ItemAttributeModifiers$"]
                    .iter()
                    .any(|part| call.contains(part))
            })
            .collect();
        assert!(
            counted.is_empty(),
            "DECLINED: no builder() was answered for the skillet; counted {counted:?}; \
             failed {failures:#?}"
        );
        panic!("NOT REACHED: ModItems did not call SkilletItem.createAttributes: {failures:#?}");
    }
    eprintln!(
        "a counted number came before the skillet by itself: {:?}",
        seen.began
    );
    assert_eq!(seen.began.len(), 1, "one class initializer, one call");
    assert!(
        !seen.lists.is_empty(),
        "DECLINED: the skillet's builder was started and no list was built: {failures:#?}"
    );
    assert_eq!(seen.lists.len(), 1, "one builder, one list");
    let list = seen.lists[0].as_obj();
    let counted = with(|state| state.backend.host().is_counted_numeric_answered());
    assert!(counted, "the amounts were not made after a counted number");

    let before = with(|state| state.unknown_count());
    let known = with(|state| state.known_attribute_list(env, list));
    let Some(entries) = known.unwrap_or_else(|why| panic!("reading the list: {why:?}")) else {
        panic!("DECLINED: {}", why_unknown(env, list));
    };
    let after = with(|state| state.unknown_count());
    assert_eq!(after, before, "reading the list counted a call");

    // Reaching the JVM builder alone does not prove that its data survived the
    // remaining Item.Properties calls and registration of the block item.
    with(|state| {
        let host = state.backend.host();
        let mut found = host
            .registrations()
            .iter()
            .filter(|row| row.registry == "minecraft:item" && row.id == "farmersdelight:skillet");
        let item = found.next().expect("no skillet item registration");
        assert!(found.next().is_none(), "duplicate skillet registration");
        let Some(horizon_native_java::RegistryDeclaration::Item { properties, .. }) =
            &item.declaration
        else {
            panic!("skillet has no typed item declaration");
        };
        let text = properties
            .get("component:minecraft:attribute_modifiers")
            .unwrap_or_else(|| {
                panic!(
                    "skillet modifiers withheld at registration, properties {:?}; {}",
                    properties.keys(),
                    why_withheld(host)
                )
            });
        let parsed: serde_json::Value = serde_json::from_str(text).unwrap();
        let expected = [
            (
                "minecraft:attack_damage",
                "minecraft:base_attack_damage",
                7.0,
            ),
            (
                "minecraft:attack_speed",
                "minecraft:base_attack_speed",
                f64::from(-3.1f32),
            ),
            (
                "minecraft:attack_knockback",
                "farmersdelight:base_attack_knockback",
                1.0,
            ),
        ];
        let rows = parsed.as_array().expect("modifier list");
        assert_eq!(rows.len(), expected.len());
        for (entry, (ty, id, amount)) in rows.iter().zip(expected) {
            assert_eq!(entry["type"], ty);
            assert_eq!(entry["id"], id);
            assert_eq!(entry["operation"], "add_value");
            assert_eq!(entry["slot"], "mainhand");
            assert_eq!(
                entry["amount"].as_f64().unwrap().to_bits(),
                amount.to_bits()
            );
        }
        assert!(host.item_attribute_type_known());
    });

    let skillet = mod_class(env, SKILLET);
    let own_id = env
        .get_static_field(&skillet, "FD_ATTACK_KNOCKBACK_UUID", IDENTIFIER_DESC)
        .unwrap()
        .l()
        .unwrap();
    let damage_id = shim_static(env, ITEM, "BASE_ATTACK_DAMAGE_ID", IDENTIFIER_DESC);
    let speed_id = shim_static(env, ITEM, "BASE_ATTACK_SPEED_ID", IDENTIFIER_DESC);
    let expected = [
        (
            "ATTACK_DAMAGE",
            damage_id,
            "minecraft:base_attack_damage",
            7.0,
        ),
        (
            "ATTACK_SPEED",
            speed_id,
            "minecraft:base_attack_speed",
            f64::from(-3.1f32),
        ),
        (
            "ATTACK_KNOCKBACK",
            own_id,
            "farmersdelight:base_attack_knockback",
            1.0,
        ),
    ];
    assert_eq!(entries.len(), expected.len(), "WRONG: {entries:?}");
    for (entry, (attribute, id, text, amount)) in entries.iter().zip(expected) {
        let found = env
            .call_method(&id, "toString", "()Ljava/lang/String;", &[])
            .and_then(|value| value.l())
            .unwrap_or_else(|_| panic!("{text}: {}", crate::java_error(env)));
        let found = String::from(env.get_string(&JString::from(found)).unwrap());
        assert_eq!(found, text, "WRONG: the id's text");
        let holder = shim_static(env, ATTRIBUTES, attribute, HOLDER_DESC);
        let (holder, id) = with(|state| {
            Ok::<_, Fail>((
                state.decode_value(env, &holder, HOLDER_DESC)?,
                state.decode_value(env, &id, IDENTIFIER_DESC)?,
            ))
        })
        .unwrap();
        assert_eq!(entry.attribute, holder, "WRONG: {attribute}");
        assert_eq!(entry.id, id, "WRONG: {attribute}");
        assert_eq!(
            entry.amount.to_bits(),
            f64::to_bits(amount),
            "WRONG: {attribute}: {} is not {amount}",
            entry.amount
        );
        assert_eq!(entry.operation, "ADD_VALUE", "WRONG: {attribute}");
        assert_eq!(entry.slot, "MAINHAND", "WRONG: {attribute}");
    }

    // The same method given the same arguments by native code, which shows nothing about them.
    // The numbers are equal, so what made the list known is the code of `ModItems`, and the
    // counted number was in force.
    let material_type = format!("L{TOOL_MATERIAL};");
    let material = env
        .get_static_field(&skillet, "SKILLET_MATERIAL", &material_type)
        .unwrap()
        .l()
        .unwrap();
    let control = env
        .call_static_method(
            &skillet,
            "createAttributes",
            format!("({material_type}FF)L{IAM};"),
            &[
                JValue::Object(&material),
                JValue::Float(5.0),
                JValue::Float(-3.1),
            ],
        )
        .and_then(|value| value.l())
        .unwrap_or_else(|_| panic!("the control: {}", crate::java_error(env)));
    assert_eq!(
        amounts(env, &control).unwrap(),
        [(7.0, false), (f64::from(-3.1f32), false), (1.0, true)],
        "the control"
    );
    let known = with(|state| state.known_attribute_list(env, &control)).unwrap();
    assert_eq!(known, None, "the control");
}

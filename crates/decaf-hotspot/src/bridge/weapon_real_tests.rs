//! Better Combat 3.2.2's own `WeaponRegistry.loadContainers`, run by `SERVER_STARTING` listeners of
//! a real Fabric launch: the production shims, bridge, `ModClassLoader`, `decaf.rt.WeaponFiles` and
//! `embed::run_listeners`. Nothing here stands in for any of them.
//!
//! The 42 files come from the jars the environment names, checked against the digests of
//! `mod/src/weapon_data_pack.rs`. The firing is given them directly, so the mod's own reading of the
//! game's packs (`weapon_snapshot.rs`) is not tested here.
//!
//! One more mod, compiled here, registers three listeners, so that each step has its own counts:
//! `Idle` does nothing, `Asks` keeps `server.getResourceManager()`, and `Loads` calls the private
//! `loadContainers` with it. Better Combat's own listener runs after them.
//! Two fresh JVMs check the same reads with and without an item order. The
//! second uses a small synthetic registry to exercise the fallback walk, not
//! to make any claims about the actual server's item membership or defaults.
//!
//! What shows the 42 opens: `loadContainers` (its class file is pinned) opens each listed `Resource`
//! once and keeps a container only for a file it could decode. So 42 containers, each equal to its
//! file decoded apart from the game's classes, are 42 answered opens. A changed file and a left out
//! one must show too. The opens are not counted one by one.
//!
//! Ignored, never skipped: run it with `--ignored`, and a missing input fails it.
use super::*;
use crate::embed::{self, ServerBoundary};
use horizon_native_java::ServerFacts;
use horizon_native_java::events::{GameListener, ServerLevels};
use jni::objects::JClass;
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{Read, Write};
use std::path::PathBuf;

const CHILD: &str = "DECAF_WEAPON_REAL_CHILD";
const REGISTRY: &str = "net.bettercombat.logic.WeaponRegistry";
/// `WeaponFiles.REGISTRY_SHA256`.
const REGISTRY_SHA256: &str = "992c3fe90362d2b81024add0d9bb25281638882a5fa4e5a8a9dc792b000eefe4";
/// The one module version `getResourceManager()` is answered for.
const RESOURCE_LOADER: &str = "META-INF/jars/fabric-resource-loader-v1-3.1.2+5d24f3835d.jar";
/// What each answered `getResourceManager()` counts.
const EXPOSED: &str =
    "bridge: MultiPackResourceManager: Fabric implementation interface unavailable";

const DRIVER: &str = r#"package decaf_weapons;

import java.io.ByteArrayInputStream;
import java.io.InputStreamReader;
import java.lang.reflect.InvocationTargetException;
import java.nio.charset.StandardCharsets;
import java.util.HashMap;
import java.util.Map;
import java.util.TreeSet;
import net.bettercombat.api.AttributesContainer;
import net.bettercombat.api.WeaponAttributesHelper;
import net.bettercombat.logic.WeaponRegistry;
import net.fabricmc.api.ModInitializer;
import net.fabricmc.fabric.api.event.lifecycle.v1.ServerLifecycleEvents;
import net.minecraft.resources.Identifier;
import net.minecraft.server.MinecraftServer;
import net.minecraft.server.packs.resources.ResourceManager;

public final class Main implements ModInitializer {
    public static ResourceManager manager;

    @Override
    public void onInitialize() {
        ServerLifecycleEvents.SERVER_STARTING.register(new Idle());
        ServerLifecycleEvents.SERVER_STARTING.register(new Asks());
        ServerLifecycleEvents.SERVER_STARTING.register(new Loads());
    }

    public static final class Idle implements ServerLifecycleEvents.ServerStarting {
        @Override
        public void onServerStarting(MinecraftServer server) {}
    }

    public static final class Asks implements ServerLifecycleEvents.ServerStarting {
        @Override
        public void onServerStarting(MinecraftServer server) {
            manager = server.getResourceManager();
        }
    }

    public static final class Loads implements ServerLifecycleEvents.ServerStarting {
        @Override
        public void onServerStarting(MinecraftServer server) {
            try {
                var load = WeaponRegistry.class.getDeclaredMethod("loadContainers", ResourceManager.class);
                load.setAccessible(true);
                load.invoke(null, manager);
            } catch (InvocationTargetException thrown) {
                if (thrown.getCause() instanceof Error error) throw error;
                throw new IllegalStateException(thrown.getCause());
            } catch (ReflectiveOperationException unavailable) {
                throw new IllegalStateException(unavailable);
            }
        }
    }

    public static String keys(Map<?, ?> containers) {
        var keys = new TreeSet<String>();
        for (Object key : containers.keySet()) keys.add(key.toString());
        return String.join("\n", keys);
    }

    /** Each file whose container is not the one its bytes give, on a line of its own. */
    public static String differences(Map<?, ?> containers, String[] keys, byte[][] files) {
        var text = new StringBuilder();
        for (int i = 0; i < keys.length; i++) {
            var id = Identifier.parse(keys[i]);
            var found = (AttributesContainer) containers.get(id);
            if (found == null) {
                text.append(keys[i]).append(" is missing\n");
                continue;
            }
            var wanted = WeaponAttributesHelper.decode(
                    new InputStreamReader(new ByteArrayInputStream(files[i]), StandardCharsets.UTF_8));
            if (wanted.parent() != null) {
                // Its parent is looked up among the loaded containers, which are compared too.
                wanted = new AttributesContainer(null, WeaponRegistry.resolveAttributes(id, wanted));
            }
            String have = WeaponAttributesHelper.encode(found);
            String want = WeaponAttributesHelper.encode(wanted);
            if (wanted.attributes() == null || !have.equals(want)) {
                text.append(keys[i]).append(" is ").append(have).append(", not ").append(want).append('\n');
            }
        }
        return text.toString();
    }
}
"#;

fn variable(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("input: {name} is not set"))
}

fn jar(name: &str) -> PathBuf {
    let path = variable(name);
    fs::canonicalize(&path).unwrap_or_else(|why| panic!("input: {name}={path}: {why}"))
}

fn entry(jar: &Path, name: &str) -> Vec<u8> {
    let mut zip = zip::ZipArchive::new(fs::File::open(jar).unwrap()).unwrap();
    let mut bytes = Vec::new();
    zip.by_name(name)
        .unwrap_or_else(|why| panic!("input: {} has no {name}: {why}", jar.display()))
        .read_to_end(&mut bytes)
        .unwrap();
    bytes
}

fn sha256(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

/// The reviewed files, from the jars, in the order of a snapshot: path, then namespace.
fn reviewed(better_combat: &Path, farmers_delight: &Path) -> Vec<(String, Vec<u8>)> {
    let list = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mod/src/weapon_data_pack.rs");
    let list = fs::read_to_string(&list).unwrap();
    let (_, rows) = list.split_once("\nconst FILES: ").expect("the list");
    let (rows, _) = rows.split_once("\n];").expect("the list's end");
    let texts: Vec<&str> = rows.split('"').skip(1).step_by(2).collect();
    assert_eq!(texts.len(), 2 * 43, "input: the reviewed list");
    let mut counts = BTreeMap::<&str, usize>::new();
    let mut files = Vec::new();
    for row in texts.chunks(2) {
        let (path, digest) = (row[0], row[1]);
        if path == "pack.mcmeta" {
            continue;
        }
        let (namespace, rest) = path
            .strip_prefix("data/")
            .and_then(|path| path.split_once('/'))
            .unwrap();
        let jar = match namespace {
            "farmersdelight" => farmers_delight,
            _ => better_combat,
        };
        let bytes = entry(jar, path);
        assert_eq!(sha256(&bytes), digest, "input: {path}");
        *counts.entry(namespace).or_default() += 1;
        files.push((format!("{namespace}:{rest}"), bytes));
    }
    let expected = [
        ("bettercombat", 33),
        ("farmersdelight", 1),
        ("minecraft", 8),
    ];
    assert_eq!(counts, BTreeMap::from(expected));
    files.sort_by(|(a, _), (b, _)| {
        let order = |id: &str| {
            let (namespace, path) = id.split_once(':').unwrap();
            (path.to_owned(), namespace.to_owned())
        };
        order(a).cmp(&order(b))
    });
    assert_eq!(files.len(), 42);
    files
}

/// The key `loadContainers` gives a file.
fn key(id: &str) -> String {
    let id = id.replace("weapon_attributes/", "");
    id.strip_suffix(".json").unwrap().to_owned()
}

/// The driver mod, compiled against the shims and Better Combat's jar.
fn driver(work: &Path, cp: &str, better_combat: &Path) -> PathBuf {
    let source = work.join("Main.java");
    let classes = work.join("classes");
    fs::write(&source, DRIVER).unwrap();
    fs::create_dir(&classes).unwrap();
    let javac = Command::new("javac")
        .args(["--release", "25", "-proc:none", "-implicit:none", "-cp"])
        .arg(format!("{cp}:{}", better_combat.display()))
        .arg("-d")
        .arg(&classes)
        .arg(&source)
        .output()
        .unwrap();
    assert!(
        javac.status.success(),
        "javac failed:\n{}",
        String::from_utf8_lossy(&javac.stderr)
    );
    let path = work.join("decaf-weapons.jar");
    let mut zip = zip::ZipWriter::new(fs::File::create(&path).unwrap());
    let options = zip::write::SimpleFileOptions::default();
    zip.start_file("fabric.mod.json", options).unwrap();
    zip.write_all(
        br#"{"schemaVersion":1,"id":"decaf_weapons","version":"1","depends":{"bettercombat":"3.2.2"},"entrypoints":{"main":["decaf_weapons.Main"]}}"#,
    )
    .unwrap();
    for class in fs::read_dir(classes.join("decaf_weapons")).unwrap() {
        let class = class.unwrap();
        let name = class.file_name().into_string().unwrap();
        zip.start_file(format!("decaf_weapons/{name}"), options)
            .unwrap();
        zip.write_all(&fs::read(class.path()).unwrap()).unwrap();
    }
    zip.finish().unwrap();
    path
}

/// What the session has counted and refused.
#[derive(Clone, Debug, PartialEq)]
struct Counts {
    calls: BTreeMap<String, usize>,
    raised: usize,
    refusals: usize,
}

impl Counts {
    fn now() -> Self {
        with(|s| Self {
            calls: s.unknown_calls().into_iter().collect(),
            raised: s.raised.len(),
            refusals: s.refusals.len(),
        })
    }

    fn since(mut self, before: &Self) -> Self {
        self.calls.retain(|call, count| {
            *count -= before.calls.get(call).copied().unwrap_or(0);
            *count > 0
        });
        self.raised -= before.raised;
        self.refusals -= before.refusals;
        self
    }
}

fn with_item_order() -> bool {
    std::env::var(CHILD).as_deref() == Ok("item-order")
}

fn starting(files: Option<WeaponFiles>) -> EventFiring {
    let mut server = ServerFacts::fresh_dedicated_server();
    if with_item_order() {
        let ids = [
            "minecraft:iron_axe",
            "minecraft:waxed_copper_block",
            "minecraft:bow",
            "minecraft:iron_sword",
        ]
        .map(str::to_owned);
        server.registries.insert(
            "minecraft:item".into(),
            Arc::new(ids.iter().cloned().collect()),
        );
        server
            .registration_order
            .insert("minecraft:item".into(), Arc::new(ids.to_vec()));
    }
    let facade = EventFacade {
        server: Arc::new(server),
        dedicated: true,
        weapon_files: files,
        ..EventFacade::default()
    };
    EventFiring::new(STARTING, Arc::new(facade), EventContext::default())
}

/// Run one listener as the embedder does, and what that counted.
fn run(
    env: &mut JNIEnv,
    listener: &GameListener,
    files: Option<&WeaponFiles>,
) -> (Result<(), String>, Counts) {
    let before = Counts::now();
    let mut ran = embed::run_listeners(env, [listener], &mut starting(files.cloned()));
    assert_eq!(ran.len(), 1);
    let ran = ran.remove(0).and_then(|run| {
        run.ran
            .then_some(())
            .ok_or_else(|| "it did not run".to_owned())
    });
    (ran, Counts::now().since(&before))
}

fn loader<'l>(env: &mut JNIEnv<'l>) -> JObject<'l> {
    env.get_static_field("decaf/rt/Driver", "loader", "Ldecaf/rt/ModClassLoader;")
        .unwrap()
        .l()
        .unwrap()
}

fn mod_class<'l>(env: &mut JNIEnv<'l>, name: &str) -> JClass<'l> {
    let loader = loader(env);
    let text = env.new_string(name).unwrap();
    let found = env
        .call_method(
            loader,
            "loadClass",
            "(Ljava/lang/String;)Ljava/lang/Class;",
            &[JValue::Object(&text)],
        )
        .and_then(|class| class.l());
    match found {
        Ok(class) => class.into(),
        Err(_) => panic!("guard: {name} does not load: {}", crate::java_error(env)),
    }
}

fn class_name(env: &mut JNIEnv, object: &JObject) -> String {
    let class = env.get_object_class(object).unwrap();
    let name = env
        .call_method(class, "getName", "()Ljava/lang/String;", &[])
        .unwrap()
        .l()
        .unwrap();
    text(env, name)
}

/// The one starting listener whose Java class is `class`, or a lambda of it.
fn listener_of<'a>(env: &mut JNIEnv, all: &'a [GameListener], class: &str) -> &'a GameListener {
    let mut names = Vec::new();
    let mut found = Vec::new();
    for listener in all.iter().filter(|listener| listener.event == STARTING) {
        let object = listener
            .registered()
            .and_then(|value| with(|s| s.pinned_object_for(value)));
        let Some(object) = object else {
            names.push("(not pinned)".to_owned());
            continue;
        };
        let name = class_name(env, object.as_obj());
        if name == class || name.starts_with(&format!("{class}$$")) {
            found.push(listener);
        }
        names.push(name);
    }
    assert_eq!(found.len(), 1, "guard: listeners of {class} in {names:?}");
    found[0]
}

/// The guards of a list and an open that can be asked about beforehand, and whether each holds.
/// `getResourceManager()`'s own are private to the host: a Mixin that fails one is named on stderr
/// by a `game mixin gate` line.
fn guards(env: &mut JNIEnv) -> Vec<(String, bool)> {
    let mut all = with(|s| {
        let mut all = vec![
            (
                "the pinned Fabric surface".to_owned(),
                s.pinned_fabric_surface(),
            ),
            (
                "both native rows".to_owned(),
                fast_rows(&s.routes).len() == 2,
            ),
        ];
        let host = s.backend.host();
        for (owner, name, descriptor) in MEMBERS {
            all.push((
                format!("the launch's Mixins on {owner} are known"),
                host.entity_mixins(owner).is_some(),
            ));
            all.push((
                format!("no Mixin may change {owner}.{name}"),
                host.game_method_exact(owner, name, descriptor),
            ));
        }
        all
    });
    // The loader keeps the digest when it defines the class.
    mod_class(env, REGISTRY);
    let loader = loader(env);
    let name = env.new_string(REGISTRY).unwrap();
    let digest = env
        .call_method(
            loader,
            "sourceDigest",
            "(Ljava/lang/String;)Ljava/lang/String;",
            &[JValue::Object(&name)],
        )
        .unwrap()
        .l()
        .unwrap();
    let digest = (!digest.is_null()).then(|| text(env, digest));
    all.push((
        format!("{REGISTRY} is unwoven and the pinned class ({digest:?})"),
        digest.as_deref() == Some(REGISTRY_SHA256),
    ));
    all
}

/// What the loaded game mod holds.
struct Loaded<'l> {
    registry: JClass<'l>,
    main: JClass<'l>,
}

impl<'l> Loaded<'l> {
    fn containers(&self, env: &mut JNIEnv<'l>) -> JObject<'l> {
        env.get_static_field(&self.registry, "containers", "Ljava/util/Map;")
            .unwrap()
            .l()
            .unwrap()
    }

    fn ask(&self, env: &mut JNIEnv<'l>, name: &str, descriptor: &str, args: &[JValue]) -> String {
        let answer = env
            .call_static_method(&self.main, name, descriptor, args)
            .and_then(|value| value.l());
        match answer {
            Ok(answer) => text(env, answer),
            Err(_) => panic!("reading the containers: {name}: {}", crate::java_error(env)),
        }
    }

    fn differences(&self, env: &mut JNIEnv<'l>, files: &WeaponFiles) -> String {
        let containers = self.containers(env);
        let count = i32::try_from(files.len()).unwrap();
        let keys = env
            .new_object_array(count, "java/lang/String", JObject::null())
            .unwrap();
        let bytes = env.new_object_array(count, "[B", JObject::null()).unwrap();
        for (row, (id, file)) in (0..count).zip(files.iter()) {
            let id = env.new_string(key(id)).unwrap();
            env.set_object_array_element(&keys, row, &id).unwrap();
            env.delete_local_ref(id).unwrap();
            let file = env.byte_array_from_slice(file).unwrap();
            env.set_object_array_element(&bytes, row, &file).unwrap();
            env.delete_local_ref(file).unwrap();
        }
        self.ask(
            env,
            "differences",
            "(Ljava/util/Map;[Ljava/lang/String;[[B)Ljava/lang/String;",
            &[
                JValue::Object(&containers),
                JValue::Object(&keys),
                JValue::Object(&bytes),
            ],
        )
    }

    /// Whether the containers are exactly those of `files`, in a map made since `old`.
    fn holds(
        &self,
        env: &mut JNIEnv<'l>,
        old: &JObject,
        files: &WeaponFiles,
    ) -> Result<(), String> {
        let containers = self.containers(env);
        if env.is_same_object(old, &containers).unwrap() {
            return Err("loadContainers stored no new map".to_owned());
        }
        let found = self.ask(
            env,
            "keys",
            "(Ljava/util/Map;)Ljava/lang/String;",
            &[JValue::Object(&containers)],
        );
        let found: BTreeSet<String> = found.lines().map(str::to_owned).collect();
        let wanted: BTreeSet<String> = files.iter().map(|(id, _)| key(id)).collect();
        if found != wanted {
            return Err(format!(
                "{} containers of {}: missing {:?}, extra {:?}",
                found.len(),
                wanted.len(),
                wanted.difference(&found).collect::<Vec<_>>(),
                found.difference(&wanted).collect::<Vec<_>>()
            ));
        }
        let differences = self.differences(env, files);
        if differences.is_empty() {
            Ok(())
        } else {
            Err(format!("other contents:\n{differences}"))
        }
    }

    /// Why the object `Asks` kept is not the running server's manager.
    fn manager(&self, env: &mut JNIEnv<'l>) -> Result<(), String> {
        let manager = env
            .get_static_field(
                &self.main,
                "manager",
                "Lnet/minecraft/server/packs/resources/ResourceManager;",
            )
            .unwrap()
            .l()
            .unwrap();
        if manager.is_null() {
            return Err("null".to_owned());
        }
        let class = class_name(env, &manager);
        if class != MANAGER.replace('/', ".") {
            return Err(format!("a {class}"));
        }
        let current = retrying(env, |s, env| {
            let manager = s.decode_value(env, &manager, MANAGER_DESC)?;
            Ok(s.is_current_manager(&manager))
        });
        match current {
            Ok(true) => Ok(()),
            other => Err(format!("not the running server's: {other:?}")),
        }
    }
}

#[test]
#[ignore = "requires Better Combat 3.2.2 and its dependencies' jars, the shims and the resolver"]
fn better_combats_own_registry_loads_its_42_files() {
    if std::env::var_os(CHILD).is_none() {
        let name = format!(
            "{}::better_combats_own_registry_loads_its_42_files",
            module_path!().split_once("::").unwrap().1
        );
        for mode in ["no-order", "item-order"] {
            let output = Command::new(std::env::current_exe().unwrap())
                .args(["--exact", &name, "--ignored", "--nocapture"])
                .env(CHILD, mode)
                .output()
                .unwrap();
            let stdout = String::from_utf8_lossy(&output.stdout);
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(
                output.status.success() && stdout.contains("1 passed"),
                "{stdout}\n{stderr}"
            );
            eprintln!("{mode}: {stderr}");
        }
        return;
    }
    let better_combat = jar("DECAF_BETTER_COMBAT_JAR");
    let fabric_api = jar("DECAF_FABRIC_API_JAR");
    let files: WeaponFiles = reviewed(&better_combat, &jar("DECAF_FARMERS_DELIGHT_JAR")).into();
    let class = format!("{}.class", REGISTRY.replace('.', "/"));
    let digest = sha256(&entry(&better_combat, &class));
    assert_eq!(digest, REGISTRY_SHA256, "input: {class}");
    entry(&fabric_api, RESOURCE_LOADER);

    // The release's shims in the place of the build's, behind Decaf's own classes.
    let shims = variable("DECAF_MODMETA_SHIMS");
    let release = format!("{shims}/shims.jar");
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
        "input: DECAF_FABRIC_CP has no shims-fabric.jar"
    );
    let work = tempfile::tempdir().unwrap();
    let jars: Vec<String> = [
        fabric_api,
        jar("DECAF_CLOTH_CONFIG_JAR"),
        jar("DECAF_PLAYER_ANIMATION_JAR"),
        better_combat.clone(),
        driver(work.path(), &cp, &better_combat),
    ]
    .into_iter()
    .map(|path| path.into_os_string().into_string().unwrap())
    .collect();
    let facts = format!("{shims}/facts.txt");
    let resolver = variable("DECAF_FABRIC_RESOLVER_CP");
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
    let (start, mut session) = embed::start_prepared(&mut env, prepared, launch.facts).unwrap();
    // Better Combat's start need not be whole: what the list needs of it is asked below.
    eprintln!(
        "{} entrypoints ran; failed: {:#?}",
        start.ran, start.failures
    );
    let listeners = session
        .with_host(|host| host.game_listeners_in_jvm(&start.jar, true))
        .unwrap()
        .listeners;
    embed::server_boundary(&mut env, ServerBoundary::Start { dedicated: true }).unwrap();
    let levels = Arc::new(ServerLevels {
        epoch: 0,
        ordered: Vec::new(),
    });
    embed::server_boundary(&mut env, ServerBoundary::Levels(Some(levels))).unwrap();
    check(&mut env, &listeners, &files);
    session.close(&mut env);
    attachment.detach().unwrap();
    // SAFETY: the session has closed and the thread has detached.
    unsafe { vm.destroy() }.unwrap();
}

fn check(env: &mut JNIEnv, listeners: &[GameListener], files: &WeaponFiles) {
    let idle = listener_of(env, listeners, "decaf_weapons.Main$Idle");
    let asks = listener_of(env, listeners, "decaf_weapons.Main$Asks");
    let loads = listener_of(env, listeners, "decaf_weapons.Main$Loads");
    let own = listener_of(env, listeners, "net.bettercombat.fabric.FabricMod");
    let better_combat = mod_class(env, "net.bettercombat.BetterCombatMod");
    let config = env
        .get_static_field(
            &better_combat,
            "config",
            "Lnet/bettercombat/config/ServerConfig;",
        )
        .unwrap()
        .l()
        .unwrap();
    assert!(!config.is_null(), "guard: Better Combat made no config");

    // Reported with whatever fails after it, so a failing getter does not hide these.
    let guards = guards(env);
    let failing: Vec<&String> = guards
        .iter()
        .filter_map(|(guard, holds)| (!holds).then_some(guard))
        .collect();
    let loaded = Loaded {
        registry: mod_class(env, REGISTRY),
        main: mod_class(env, "decaf_weapons.Main"),
    };

    // What a firing counts by itself, once anything counted only the first time has been.
    let (ran, first) = run(env, idle, Some(files));
    assert_eq!(ran, Ok(()), "an idle listener");
    let (ran, quiet) = run(env, idle, Some(files));
    assert_eq!(ran, Ok(()), "an idle listener");
    eprintln!("an idle firing counts {first:?}, then {quiet:?}");

    let (ran, counted) = run(env, asks, Some(files));
    let manager = loaded.manager(env);
    assert!(
        ran.is_ok() && manager.is_ok(),
        "guard: getResourceManager(): {ran:?}, manager {manager:?}, counted {counted:?}; \
         also failing: {failing:?}"
    );
    assert!(failing.is_empty(), "guard: {failing:?}");
    let mut exposed = quiet.clone();
    *exposed.calls.entry(EXPOSED.to_owned()).or_default() += 1;
    assert_eq!(counted, exposed, "getResourceManager() counts one exposure");

    let old = loaded.containers(env);
    let (ran, counted) = run(env, loads, Some(files));
    assert_eq!(ran, Ok(()), "guard: list or open: counted {counted:?}");
    assert_eq!(counted, quiet, "a list and 42 opens count nothing");
    assert_eq!(loaded.holds(env, &old, files), Ok(()));
    assert!(
        with(|s| s.weapon_window.is_none()),
        "the window stayed open"
    );

    // The containers are this firing's files: one other text, and one file less.
    const CHANGED: &str = "bettercombat:weapon_attributes/anchor.json";
    let mut altered = files.to_vec();
    let (left_out, _) = altered.pop().unwrap();
    let anchor = altered.iter_mut().find(|(id, _)| id == CHANGED).unwrap();
    anchor.1 = br#"{"attributes":{"category":"decaf_control"}}"#.to_vec();
    let altered: WeaponFiles = altered.into();
    let old = loaded.containers(env);
    let (ran, counted) = run(env, loads, Some(&altered));
    assert_eq!(ran, Ok(()), "41 files: counted {counted:?}");
    assert_eq!(loaded.holds(env, &old, &altered), Ok(()));
    let differences = loaded.differences(env, files);
    let named: Vec<&str> = differences
        .lines()
        .filter_map(|line| line.split_once(" is ").map(|(key, _)| key))
        .collect();
    assert_eq!(
        named,
        [key(CHANGED), key(&left_out)],
        "the comparison sees both changes: {differences}"
    );

    // Better Combat's own listener makes both calls. What it does after the list is not this
    // test's: it is printed, and may fail.
    let old = loaded.containers(env);
    let (ran, counted) = run(env, own, Some(files));
    eprintln!("Better Combat's own listener: {ran:?}, counted {counted:#?}");
    if with_item_order() {
        assert!(
            !counted
                .calls
                .keys()
                .any(|call| call.contains("MappedRegistry#keySet(")),
            "the supplied item order should make the registry walk available: {ran:?} {counted:?}"
        );
    }
    let held = loaded.holds(env, &old, files);
    assert_eq!(held, Ok(()), "its own listener: {ran:?}, {counted:?}");
    assert_eq!(counted.calls.get(EXPOSED), Some(&1), "{counted:?}");
    let refused: Vec<&String> = counted
        .calls
        .keys()
        .filter(|call| {
            ["#getResourceManager", "packs/resources/", "weapon files"]
                .iter()
                .any(|part| call.contains(part))
        })
        .collect();
    assert!(refused.is_empty(), "{refused:?}");

    // Without files nothing is listed, though the manager is the same one.
    let old = loaded.containers(env);
    for (listener, what) in [(loads, "a list"), (asks, "getResourceManager()")] {
        let (ran, counted) = run(env, listener, None);
        assert_ne!(counted, quiet, "{what} without files: {ran:?}");
    }
    let new = loaded.containers(env);
    assert!(
        env.is_same_object(&old, &new).unwrap(),
        "containers without files"
    );
}

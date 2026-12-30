//! `decaf.rt.StackCallbacks` against Kiwi's own attack listener: the object Kiwi's call site makes
//! is the one it admits, on a cold and a warm rewrite cache, and nothing else is.
//!
//! `DECAF_KIWI_JAR` names Kiwi-mc26.3-Fabric-26.3.2.jar. Its classes are packed unchanged, `KUtil`
//! too, except `Kiwi`: `onInitialize` is cut to its own `AttackEntityCallback.EVENT.register(
//! KUtil::onAttackEntity)` (offsets 946 to 956, with Kiwi's constant pool and bootstrap entry),
//! and returns the listener it registered. The rest of that method starts all of Kiwi, which
//! needs its Mixins and Fabric API. So this doesn't show that Kiwi's initializer gets that far.
//!
//! Skipped without the jar, failed with `DECAF_REQUIRE_KIWI=1`; the other inputs are the parent's.
use super::lifecycle::mod_class;
use super::{Work, fixture, inputs};
use decaf_hotspot::embed::{self, ServerBoundary};
use decaf_hotspot::vm::{Vm, VmConfig};
use horizon_native_java::events::{
    EventContext, EventFacade, EventFiring, FacadeEntity, FacadeFrame, FacadeLevel, FacadePlayer,
    FacadeStack, GameEvent, GameListener, HeldItems, ServerLevels,
};
use jni::JNIEnv;
use jni::objects::{JObject, JString, JValue};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};

const KIWI: &str = "snownee/kiwi/Kiwi.class";
const KIWI_SHA256: &str = "6c8396a392daee23b15c255a710c19040379e901aaf5f11bda9fbf54a1ca94cc";
const KUTIL: &str = "snownee/kiwi/util/KUtil.class";
/// The bytes `decaf.rt.StackCallbacks` is pinned to.
const KUTIL_SHA256: &str = "e0489ff4b6ea262dfabfcb51325cf91877dc281a092bb0b3c1b7ae3dda92d2ca";

const CALLBACK: &str = "Lnet/fabricmc/fabric/api/event/player/AttackEntityCallback;";
const OVER: &str = "minecraft:overworld";

/// All but `kwa/X` is compile-only.
const MOD: &[(&str, &str)] = &[
    (
        "net/minecraft/world/entity/Entity",
        "package net.minecraft.world.entity; public abstract class Entity {}",
    ),
    (
        "net/minecraft/world/phys/EntityHitResult",
        "package net.minecraft.world.phys; public class EntityHitResult {}",
    ),
    (
        "net/fabricmc/fabric/api/event/player/AttackEntityCallback",
        r#"package net.fabricmc.fabric.api.event.player;
import net.fabricmc.fabric.api.event.Event;
public interface AttackEntityCallback {
    Event<AttackEntityCallback> EVENT = null;
    net.minecraft.world.InteractionResult interact(net.minecraft.world.entity.player.Player player,
        net.minecraft.world.level.Level level, net.minecraft.world.InteractionHand hand,
        net.minecraft.world.entity.Entity entity, net.minecraft.world.phys.EntityHitResult hit);
}"#,
    ),
    (
        "snownee/kiwi/Kiwi",
        r#"package snownee.kiwi;
public class Kiwi {
    public static net.fabricmc.fabric.api.event.player.AttackEntityCallback onInitialize() { return null; }
}"#,
    ),
    (
        "snownee/kiwi/util/KUtil",
        r#"package snownee.kiwi.util;
public class KUtil {
    public static net.minecraft.world.InteractionResult onAttackEntity(
        net.minecraft.world.entity.player.Player player, net.minecraft.world.level.Level level,
        net.minecraft.world.InteractionHand hand, net.minecraft.world.entity.Entity entity,
        net.minecraft.world.phys.EntityHitResult hit) { return null; }
}"#,
    ),
    (
        "kwa/X",
        r#"package kwa;
import net.fabricmc.api.ModInitializer;
import net.fabricmc.fabric.api.event.player.AttackEntityCallback;
import snownee.kiwi.Kiwi;
import snownee.kiwi.util.KUtil;
public class X implements ModInitializer {
    /** What Kiwi registered. */
    static AttackEntityCallback kiwi;
    /** The same method, from another mod's call site. */
    static AttackEntityCallback reference;
    /** A lambda around the same method. */
    static AttackEntityCallback wrapper;
    /** A capturing reference to Kiwi's own listener. */
    static AttackEntityCallback forward;
    @Override public void onInitialize() {
        // No frame: answers PASS. As in the game, KUtil is initialized before the first attack.
        KUtil.onAttackEntity(null, null, null, null, null);
        kiwi = Kiwi.onInitialize();
        reference = KUtil::onAttackEntity;
        wrapper = (player, level, hand, entity, hit) -> KUtil.onAttackEntity(player, level, hand, entity, hit);
        forward = kiwi::interact;
        AttackEntityCallback.EVENT.register(wrapper);
    }
}
"#,
    ),
];

fn u2(class: &[u8], at: usize) -> usize {
    usize::from(u16::from_be_bytes([class[at], class[at + 1]]))
}

fn u4(class: &[u8], at: usize) -> usize {
    u32::from_be_bytes(class[at..at + 4].try_into().unwrap()) as usize
}

/// The UTF-8 constants of `class` by index, and the offset after its constant pool.
fn pool(class: &[u8]) -> (HashMap<usize, &[u8]>, usize) {
    let mut texts = HashMap::new();
    let (mut at, mut index) = (10, 1);
    while index < u2(class, 8) {
        let (size, slots) = match class[at] {
            1 => {
                let size = 3 + u2(class, at + 1);
                texts.insert(index, &class[at + 3..at + size]);
                (size, 1)
            }
            3 | 4 | 9..=12 | 17 | 18 => (5, 1),
            5 | 6 => (9, 2),
            7 | 8 | 16 | 19 | 20 => (3, 1),
            15 => (4, 1),
            tag => panic!("constant tag {tag}"),
        };
        at += size;
        index += slots;
    }
    (texts, at)
}

/// The offset after the field or method at `at`.
fn member_end(class: &[u8], at: usize) -> usize {
    (0..u2(class, at + 6)).fold(at + 8, |at, _| at + 6 + u4(class, at + 2))
}

/// `Kiwi.class` with `onInitialize` cut to its attack listener's registration (module docs).
fn cut(class: &[u8]) -> Vec<u8> {
    let (texts, pool_end) = pool(class);
    let fields = pool_end + 8 + 2 * u2(class, pool_end + 6);
    let methods = (0..u2(class, fields)).fold(fields + 2, |at, _| member_end(class, at));
    let mut method = methods + 2;
    while texts[&u2(class, method + 2)] != b"onInitialize" {
        method = member_end(class, method);
    }
    assert_eq!(texts[&u2(class, method + 4)], b"()V");
    assert_eq!(u2(class, method + 6), 1, "one attribute");
    assert_eq!(texts[&u2(class, method + 8)], b"Code");
    // The attribute's header is 6 bytes, then the stack, the locals and the code's length.
    let code = method + 8 + 6 + 8;
    let site = &class[code + 946..code + 957];
    // getstatic EVENT, invokedynamic, invokevirtual register
    assert_eq!(
        [site[0], site[3], site[6], site[7], site[8]],
        [0xb2, 0xba, 0, 0, 0xb6],
        "{site:x?}"
    );
    // A dup_x1 before the register, and an areturn after it, return the registered object.
    let body = [&site[..8], &[0x5a][..], &site[8..], &[0xb0][..]].concat();
    let returns = format!("(){CALLBACK}");
    let descriptor = *texts
        .iter()
        .find(|(_, text)| **text == returns.as_bytes())
        .expect("the call site's own type")
        .0;
    let length = u32::try_from(body.len()).unwrap();
    [
        &class[..method + 4],
        &u16::try_from(descriptor).unwrap().to_be_bytes()[..],
        &class[method + 6..method + 10],
        &(12 + length).to_be_bytes()[..],
        &class[method + 14..method + 18],
        &length.to_be_bytes()[..],
        &body[..],
        // No exception table, no attributes.
        &[0; 4][..],
        &class[member_end(class, method)..],
    ]
    .concat()
}

/// `class` with one more constant, which nothing names: the same code, other bytes.
pub(super) fn with_a_spare_constant(class: &[u8]) -> Vec<u8> {
    let (_, end) = pool(class);
    let count = u16::try_from(u2(class, 8) + 1).unwrap();
    [
        &class[..8],
        &count.to_be_bytes()[..],
        &class[10..end],
        &b"\x01\x00\x05probe"[..],
        &class[end..],
    ]
    .concat()
}

pub(super) fn sha256(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

/// `out`: the fixture's entries and Kiwi's classes, with `KUtil` changed when `changed`. The
/// digest of the `KUtil` it holds.
fn with_kiwi(fixture: &Path, kiwi: &Path, out: &Path, changed: bool) -> String {
    let mut jar = ZipWriter::new(fs::File::create(out).unwrap());
    let (mut cuts, mut digest) = (0, None);
    for (path, all) in [(fixture, true), (kiwi, false)] {
        let mut archive = ZipArchive::new(fs::File::open(path).unwrap()).unwrap();
        for index in 0..archive.len() {
            let mut entry = archive.by_index(index).unwrap();
            let name = entry.name().unwrap().into_owned();
            if !all && !(name.starts_with("snownee/kiwi/") && name.ends_with(".class")) {
                continue;
            }
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes).unwrap();
            if name == KIWI {
                assert_eq!(sha256(&bytes), KIWI_SHA256, "{}", path.display());
                bytes = cut(&bytes);
                cuts += 1;
            } else if name == KUTIL {
                assert_eq!(sha256(&bytes), KUTIL_SHA256, "{}", path.display());
                if changed {
                    bytes = with_a_spare_constant(&bytes);
                }
                digest = Some(sha256(&bytes));
            }
            jar.start_file(name, SimpleFileOptions::default()).unwrap();
            jar.write_all(&bytes).unwrap();
        }
    }
    jar.finish().unwrap();
    assert_eq!(cuts, 1, "{KIWI} in {}", kiwi.display());
    digest.expect("KUtil in Kiwi's jar")
}

/// What the bridge asks before it runs a listener (`bridge/stack_window.rs`).
fn keeps_no_stack(env: &mut JNIEnv<'_>, callback: &JObject<'_>) -> bool {
    env.call_static_method(
        "decaf/rt/StackCallbacks",
        "keepsNoStack",
        "(Ljava/lang/Object;)Z",
        &[JValue::Object(callback)],
    )
    .unwrap()
    .z()
    .unwrap()
}

/// Hit frame 42, which holds a map, with a stick: why the listener failed, or `None`.
fn hit(env: &mut JNIEnv<'_>, listener: &GameListener) -> Option<String> {
    let stack = |item: &str| FacadeStack {
        item: item.into(),
        count: 1,
    };
    let facade = EventFacade {
        dedicated: true,
        entity_incarnations: [(42, 1)].into(),
        players: vec![FacadePlayer {
            uuid: 1,
            session: 1,
            life: 1,
            level: Some(OVER.into()),
            ..Default::default()
        }],
        levels: vec![FacadeLevel {
            id: OVER.into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    let context = EventContext {
        player: Some(1),
        level: Some(OVER.into()),
        entity: Some(FacadeEntity {
            id: 42,
            kind: "minecraft:item_frame".into(),
            level: None,
        }),
        frame: Some(FacadeFrame {
            item: Some(Some(stack("minecraft:map"))),
            no_gravity: Some(false),
            invisible: Some(false),
            invulnerable: Some(false),
            writable: false,
        }),
        held: Some(HeldItems {
            main_hand: Some(stack("minecraft:stick")),
            ..Default::default()
        }),
        ..Default::default()
    };
    let mut firing = EventFiring::new(GameEvent::AttackEntity, Arc::new(facade), context);
    let mut ran = embed::run_listeners(env, [listener], &mut firing);
    assert_eq!(ran.len(), 1);
    match ran.remove(0) {
        Ok(run) => {
            assert!(run.ran && !run.stop, "{run:?}");
            None
        }
        Err(why) => Some(why),
    }
}

/// One launch of `jar`, whose `KUtil` has `digest`. `case`: `cold`, `warm` or `changed`.
fn launch(cp: &str, facts: &Path, jar: &Path, digest: &str, case: &str) {
    let vm = Vm::create(&VmConfig::from_env(cp).unwrap()).unwrap();
    let mut att = vm.attach().unwrap();
    // SAFETY: the environment and all local references stay on this attachment.
    let mut env = unsafe { att.raw_env() };
    let resolver = std::env::var("DECAF_FABRIC_RESOLVER_CP").unwrap();
    let jars = [jar.to_str().unwrap().to_owned()];
    let launch = embed::FabricLaunch {
        jars: &jars,
        kind: "fabric",
        facts: facts.to_str().unwrap(),
        resolver: &resolver,
        game_version: Some("26.3"),
    };
    let (start, mut session) = embed::start_fabric(&mut env, &launch).unwrap();
    assert_eq!(start.ran, 1, "{:?}", start.failures);

    let loader = env
        .get_static_field("decaf/rt/Driver", "loader", "Ldecaf/rt/ModClassLoader;")
        .unwrap()
        .l()
        .unwrap();
    // Before anything else loads: a warm launch took every class, Kiwi's two too, from the cache.
    let [hits, rewritten] = ["cacheHits", "transformed"]
        .map(|field| env.get_field(&loader, field, "I").unwrap().i().unwrap());
    if case == "warm" {
        assert!(hits > 0 && rewritten == 0, "{hits} {rewritten}");
    } else {
        assert!(hits == 0 && rewritten > 0, "{case}: {hits} {rewritten}");
    }
    let owner = env.new_string("snownee.kiwi.util.KUtil").unwrap();
    let recorded = env
        .call_method(
            &loader,
            "sourceDigest",
            "(Ljava/lang/String;)Ljava/lang/String;",
            &[JValue::Object(&owner)],
        )
        .unwrap()
        .l()
        .unwrap();
    assert!(!recorded.is_null(), "KUtil was not loaded, or was woven");
    let recorded = JString::from(recorded);
    let recorded: String = env.get_string(&recorded).unwrap().into();
    assert_eq!(recorded, digest);

    let class = mod_class(&mut env, "kwa.X");
    let known = case != "changed";
    for (field, expected) in [
        ("kiwi", known),
        ("reference", false),
        ("wrapper", false),
        ("forward", false),
    ] {
        let callback = env
            .get_static_field(&class, field, CALLBACK)
            .unwrap()
            .l()
            .unwrap();
        assert!(!callback.is_null(), "{field}");
        assert_eq!(
            keeps_no_stack(&mut env, &callback),
            expected,
            "{case}: {field}"
        );
    }
    assert!(!keeps_no_stack(&mut env, &JObject::null()));

    // The same answer through the bridge, for the object it pinned at the registration.
    let listeners = session
        .with_host(|host| host.game_listeners_in_jvm(&start.jar, true))
        .unwrap()
        .listeners;
    let attacks: Vec<_> = listeners
        .iter()
        .filter(|listener| listener.event == GameEvent::AttackEntity)
        .collect();
    let [kiwi, wrapper] = attacks[..] else {
        panic!("{} attack listeners", attacks.len());
    };
    embed::server_boundary(&mut env, ServerBoundary::Start { dedicated: true }).unwrap();
    let levels = Arc::new(ServerLevels {
        epoch: 17,
        ordered: vec![(OVER.into(), 0)],
    });
    embed::server_boundary(&mut env, ServerBoundary::Levels(Some(levels))).unwrap();
    for (name, listener, released) in [("kiwi", kiwi, known), ("wrapper", wrapper, false)] {
        // A collection between two hits frees the first one's stacks, so not every later hit
        // of an unknown listener has to refuse. One does.
        let failures: Vec<_> = (0..4).filter_map(|_| hit(&mut env, listener)).collect();
        assert_eq!(
            failures.is_empty(),
            released,
            "{case}: {name}: {failures:?}"
        );
        assert!(
            failures
                .iter()
                .all(|why| why.contains("unresolved host identity")),
            "{case}: {name}: {failures:?}"
        );
    }

    session.close(&mut env);
    att.detach().unwrap();
    // SAFETY: the session has closed and the thread has detached.
    let _ = unsafe { vm.destroy() };
}

/// HotSpot permits one VM per process, so each launch is a child of its own.
#[test]
#[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) and pinned pack mod jar (DECAF_KIWI_JAR)"]
fn only_kiwis_own_attack_listener_keeps_no_stack() {
    const TEST: &str = "kiwi_attack::only_kiwis_own_attack_listener_keeps_no_stack";
    const CASE: &str = "DECAF_TEST_KIWI_ATTACK";
    const JAR: &str = "DECAF_TEST_KIWI_ATTACK_JAR";
    const DIGEST: &str = "DECAF_TEST_KIWI_ATTACK_DIGEST";
    let Some(inputs) = inputs() else { return };
    if let Ok(case) = std::env::var(CASE) {
        let jar = PathBuf::from(std::env::var_os(JAR).unwrap());
        let digest = std::env::var(DIGEST).unwrap();
        launch(&inputs.cp, &inputs.facts, &jar, &digest, &case);
        return;
    }
    let Some(kiwi) = std::env::var_os("DECAF_KIWI_JAR").map(PathBuf::from) else {
        decaf_hotspot::test_skip::skip_missing(
            "only_kiwis_own_attack_listener_keeps_no_stack",
            "needs DECAF_KIWI_JAR (pinned pack mod jar)",
            &["DECAF_REQUIRE_KIWI"],
        );
        return;
    };
    let work = Work(std::env::temp_dir().join(format!("decaf-embed-kwa-{}", std::process::id())));
    let _ = fs::remove_dir_all(&work.0);
    let rewrites = work.0.join("rewrites");
    fs::create_dir_all(&rewrites).unwrap();
    // Only package `kwa` goes into the fixture's jar.
    let fixture = fixture(&work.0, MOD, "kwa", "X");
    let [pinned, changed] = [false, true].map(|changed| {
        let jar = work.0.join(format!("kwa-with-kiwi-{changed}.jar"));
        let digest = with_kiwi(&fixture, &kiwi, &jar, changed);
        (jar, digest)
    });
    assert_eq!(pinned.1, KUTIL_SHA256);
    assert_ne!(changed.1, KUTIL_SHA256);
    // `changed` last: the pinned jar's rewrites are in the cache by then.
    for (case, (jar, digest)) in [("cold", &pinned), ("warm", &pinned), ("changed", &changed)] {
        let child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", TEST, "--nocapture", "--include-ignored"])
            .env(CASE, case)
            .env(JAR, jar)
            .env(DIGEST, digest)
            .env(
                "DECAF_JVM_OPTS",
                format!("-Ddecaf.rewrite.cache={}", rewrites.display()),
            )
            .output()
            .unwrap();
        // An obsolete --exact name exits successfully having run zero tests.
        let stdout = String::from_utf8_lossy(&child.stdout);
        let stderr = String::from_utf8_lossy(&child.stderr);
        assert!(
            child.status.success() && stdout.contains("1 passed"),
            "{case}: {stdout} {stderr}"
        );
    }
}

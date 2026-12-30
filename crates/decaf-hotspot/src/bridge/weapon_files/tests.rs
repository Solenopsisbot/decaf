//! [`weapon_files`](super): the windows with no JVM, then the native on the production Fabric
//! shims. `tests/fixtures/weapon_bridge` replaces `decaf.rt.WeaponFiles` there, so these tests are
//! of the bridge's half. The Java half has its own (`tests/fixtures/weapon_files`).
use super::*;
use crate::vm::{Vm, VmConfig};
use horizon_native_java::GameMixins;
use horizon_native_java::events::{EventContext, EventFacade, EventFiring, GameEvent};
use std::collections::BTreeSet;
use std::path::Path;
use std::process::Command;

/// Better Combat's own jar on the runtime's own classes, with no stand-in.
mod real;

const STARTING: GameEvent = GameEvent::ServerStarting;

fn two_files() -> WeaponFiles {
    vec![
        (
            "bettercombat:weapon_attributes/axe.json".to_owned(),
            b"{}".to_vec(),
        ),
        (
            "minecraft:weapon_attributes/axe.json".to_owned(),
            vec![0, 0xff],
        ),
    ]
    .into()
}

fn firing(event: GameEvent, weapon_files: Option<WeaponFiles>) -> Option<EventFiring> {
    let facade = EventFacade {
        weapon_files,
        ..EventFacade::default()
    };
    Some(EventFiring::new(
        event,
        facade.into(),
        EventContext::default(),
    ))
}

fn state() -> State {
    let mut state = State::new(StdHost::new(), Facts::default());
    state.ensure_models_bound().unwrap();
    state
}

/// Only a server starting firing that carries files opens a window. Each has a number of its own,
/// and an inner one gives the outer one back.
#[test]
fn a_window_is_one_listener_call_of_a_firing_with_files() {
    let mut state = state();
    for other in [
        None,
        firing(STARTING, None),
        firing(STARTING, Some(Arc::from([]))),
        firing(GameEvent::ServerStarted, Some(two_files())),
    ] {
        state.backend.host().set_game_event_firing(other);
        assert!(state.open_weapon_window().is_none());
        assert!(state.weapon_window.is_none());
    }
    state
        .backend
        .host()
        .set_game_event_firing(firing(STARTING, Some(two_files())));
    let number = |state: &State| state.weapon_window.as_ref().unwrap().firing;

    let before = state.open_weapon_window().unwrap();
    assert!(before.is_none());
    let outer = number(&state);
    assert_ne!(outer, 0);
    // Nothing was listed, so nothing can be opened.
    assert_eq!(state.weapon_listing(), None);
    let kept = state.open_weapon_window().unwrap();
    assert!(number(&state) > outer);
    assert!(
        !state.close_weapon_window(kept),
        "the runtime was not asked"
    );
    assert_eq!(number(&state), outer);

    let window = state.weapon_window.as_mut().unwrap();
    window.manager = Some(Value::Host(HostRef::new(
        HostKind::GameSingleton,
        MANAGER_KEY,
    )));
    assert!(state.close_weapon_window(before), "the runtime was asked");
    assert!(state.weapon_window.is_none());

    // The same firing's next listener.
    assert!(state.open_weapon_window().is_some());
    assert!(number(&state) > outer);
}

#[test]
fn weapon_selector_marks_are_local_to_dispatch() {
    let mut state = state();
    let before = state.weapon_marks();
    state.raised.push("worker".into());
    state.thread_raised += 1;
    assert_eq!(state.weapon_marks(), before);
    state.raised.push("selector".into());
    assert_ne!(state.weapon_marks(), before);
}

/// Only a running server's own handle is its manager.
#[test]
fn the_manager_is_the_running_servers() {
    let named = |key: &str| Value::Host(HostRef::new(HostKind::GameSingleton, key));
    let mut state = state();
    assert!(!state.is_current_manager(&named(MANAGER_KEY)), "no server");

    state.backend.host().start_server_views();
    let host = state.backend.host();
    let manager = host.scope_server_level(named(MANAGER_KEY));
    let ops = host.scope_server_level(named("game/server-owned/ops"));
    assert!(state.is_current_manager(&manager));
    assert!(!state.is_current_manager(&ops));
    assert!(!state.is_current_manager(&named(MANAGER_KEY)), "unscoped");
    assert!(!state.is_current_manager(&Value::Ref(None)));

    state.server_stopped = true;
    assert!(!state.is_current_manager(&manager), "stopped");
    state.server_stopped = false;
    state.backend.host().begin_server_stopped(None);
    assert!(!state.is_current_manager(&manager), "stopping has run");
    state.backend.host().start_server_views();
    assert!(!state.is_current_manager(&manager), "the next server's");
}

#[test]
fn an_unknown_mixin_selection_answers_nothing() {
    let mut host = StdHost::new();
    assert!(unwoven(&host));
    host.install_game_mixins(GameMixins::Pending);
    assert!(!unwoven(&host));
    // A selected Mixin whose code was not read, on each class an answer stands for.
    for (owner, ..) in MEMBERS {
        let rows: BTreeMap<String, BTreeSet<String>> =
            [("fx/M".to_owned(), [owner.to_owned()].into())].into();
        let selection = horizon_native_java::Selection::build(&rows, vec![], &|_| None);
        host.install_game_mixins(GameMixins::Selected(selection.into()));
        assert!(!unwoven(&host), "{owner}");
    }
}

#[test]
fn only_files_of_the_folder_are_listed() {
    assert!(in_folder("a:weapon_attributes/b.json"));
    for id in [
        "weapon_attributes/b.json",
        "a:weapon_attributes",
        "a:weapon_attributes_2/b.json",
        "a:recipe/weapon_attributes/b.json",
    ] {
        assert!(!in_folder(id), "{id}");
    }
}

const PROBE: &str = "demo/WeaponBridgeProbe";

/// A static call that answers a reference, or the text of what it threw.
fn call_static<'l>(
    env: &mut JNIEnv<'l>,
    class: &str,
    name: &str,
    descriptor: &str,
    args: &[JValue],
) -> Result<JObject<'l>, String> {
    let answer = env.call_static_method(class, name, descriptor, args);
    answer
        .and_then(|value| value.l())
        .map_err(|_| crate::java_error(env))
}

fn text(env: &mut JNIEnv, object: JObject) -> String {
    env.get_string(&JString::from(object)).unwrap().into()
}

fn log(env: &mut JNIEnv) -> String {
    let log = call_static(env, RUNTIME, "log", "()Ljava/lang/String;", &[]).unwrap();
    text(env, log)
}

fn number(env: &mut JNIEnv) -> i64 {
    env.call_static_method(RUNTIME, "number", "()J", &[])
        .unwrap()
        .j()
        .unwrap()
}

fn next(env: &mut JNIEnv, mode: &str, manager: &JObject) {
    let mode = env.new_string(mode).unwrap();
    env.call_static_method(
        RUNTIME,
        "next",
        "(Ljava/lang/String;Ljava/lang/Object;)V",
        &[JValue::Object(&mode), JValue::Object(manager)],
    )
    .unwrap();
}

fn list_folder<'l>(
    env: &mut JNIEnv<'l>,
    manager: &JObject,
    folder: &str,
) -> Result<JObject<'l>, String> {
    let folder = env.new_string(folder).unwrap();
    call_static(
        env,
        PROBE,
        "list",
        "(Ljava/lang/Object;Ljava/lang/String;)Ljava/lang/Object;",
        &[JValue::Object(manager), JValue::Object(&folder)],
    )
}

fn probe<'l>(env: &mut JNIEnv<'l>, name: &str, on: &JObject) -> Result<JObject<'l>, String> {
    let answers = if name == "read" {
        "(Ljava/lang/Object;)Ljava/lang/String;"
    } else {
        "(Ljava/lang/Object;)Ljava/lang/Object;"
    };
    call_static(env, PROBE, name, answers, &[JValue::Object(on)])
}

fn marks() -> (usize, usize) {
    with(State::weapon_marks)
}

fn fire(firing: Option<EventFiring>) {
    with(|s| s.backend.host().set_game_event_firing(firing));
}

fn manager<'l>(env: &mut JNIEnv<'l>) -> JObject<'l> {
    let value = Value::Host(HostRef::new(HostKind::GameSingleton, MANAGER_KEY));
    retrying(env, |s, env| {
        s.encode_value(
            env,
            value.clone(),
            "Lnet/minecraft/server/packs/resources/ResourceManager;",
        )
    })
    .expect("the server's manager has an exact object")
}

/// Refused, or the placeholder of a counted call: never a listing.
fn not_listed(env: &mut JNIEnv, answer: Result<JObject, String>) -> bool {
    answer.map_or(true, |answer| {
        answer.is_null() || !env.is_instance_of(&answer, "java/util/TreeMap").unwrap()
    })
}

/// `folder`'s list takes its route: the runtime is not asked, and the call is counted.
fn takes_its_route(env: &mut JNIEnv, manager: &JObject, folder: &str, why: &str) {
    assert_eq!(log(env), "", "{why}: before");
    let before = marks();
    let answer = list_folder(env, manager, folder);
    assert!(not_listed(env, answer), "{why}");
    assert_ne!(marks(), before, "{why}: not counted");
    assert_eq!(log(env), "", "{why}: the runtime was asked");
}

/// `resource` opens nothing: the call is refused and counted.
fn stays_closed(env: &mut JNIEnv, resource: &JObject, why: &str) {
    let before = marks();
    assert!(probe(env, "open", resource).is_err(), "{why}");
    assert_ne!(marks(), before, "{why}: not counted");
}

const LISTED: &str =
    "list bettercombat:weapon_attributes/axe.json minecraft:weapon_attributes/axe.json\n";

#[test]
#[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
fn a_starting_listener_lists_and_opens_its_firings_files() {
    let (Ok(shims), Ok(cp)) = (
        std::env::var("DECAF_MODMETA_SHIMS"),
        std::env::var("DECAF_FABRIC_CP"),
    ) else {
        crate::test_skip::skip_missing(
            "a_starting_listener_lists_and_opens_its_firings_files",
            "needs DECAF_MODMETA_SHIMS and DECAF_FABRIC_CP",
            &["DECAF_REQUIRE_MODMETA"],
        );
        return;
    };
    if std::env::var_os("DECAF_WEAPON_FILES_CHILD").is_none() {
        let name = format!(
            "{}::a_starting_listener_lists_and_opens_its_firings_files",
            module_path!().split_once("::").unwrap().1
        );
        let output = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", &name, "--include-ignored", "--nocapture"])
            .env("DECAF_WEAPON_FILES_CHILD", "1")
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
    let facts = Facts::read(&format!("{shims}/facts.txt")).unwrap();
    assert!(facts.pinned_fabric_surface());
    let cp = std::iter::once(format!("{shims}/shims.jar"))
        .chain(
            cp.split(':')
                .filter(|p| !p.is_empty() && !p.ends_with("shims-fabric.jar"))
                .map(str::to_owned),
        )
        .collect::<Vec<_>>()
        .join(":");
    let classes = tempfile::tempdir().unwrap();
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/weapon_bridge");
    let javac = Command::new("javac")
        .args(["--release", "25", "-proc:none", "-implicit:none", "-cp"])
        .arg(&cp)
        .arg("-d")
        .arg(classes.path())
        .arg(fixtures.join("decaf/rt/WeaponFiles.java"))
        .arg(fixtures.join("demo/WeaponBridgeProbe.java"))
        .output()
        .unwrap();
    assert!(
        javac.status.success(),
        "javac failed:\n{}",
        String::from_utf8_lossy(&javac.stderr)
    );
    // The stand-in comes before the class it replaces.
    let cp = format!("{}:{cp}", classes.path().display());
    let vm = Vm::create(&VmConfig::from_env(&cp).unwrap()).unwrap();
    let mut attachment = vm.attach().unwrap();
    // SAFETY: every JNI reference stays inside this test attachment.
    let mut env = unsafe { attachment.raw_env() };
    assert!(!runtime_ready(&mut env, "decaf/rt/AbsentWeaponRuntime"));
    assert!(!runtime_ready(&mut env, "java/lang/Object"));
    assert!(!env.exception_check().unwrap());
    assert!(runtime_ready(&mut env, RUNTIME));
    let result = scope(&mut env, |env| {
        crate::sandbox::register(env)?;
        let _session = install(State::try_new(StdHost::with_counted_history(), facts)?);
        // The reload probe needs the same concrete server shim as a live listener.
        with(|s| s.set_server_class(false))?;
        with(|s| s.start_server(false))?;
        assert_eq!(with(|s| fast_rows(&s.routes).len()), 2, "both rows");
        let manager = manager(env);
        answers(env, &manager);
        ends(env, &manager);
        refuses(env, &manager);
        Ok(())
    });
    attachment.detach().unwrap();
    // SAFETY: the only attachment is gone.
    unsafe { vm.destroy() }.unwrap();
    result.unwrap();
}

fn answers(env: &mut JNIEnv, manager: &JObject) {
    fire(firing(STARTING, Some(two_files())));
    takes_its_route(env, manager, FOLDER, "no listener runs");

    let mut numbers = Vec::new();
    let mut kept = Vec::new();
    for _ in 0..2 {
        fire(firing(STARTING, Some(two_files())));
        let first = during(env, |env| {
            let before = marks();
            let map = list_folder(env, manager, FOLDER).unwrap();
            let read = probe(env, "read", &map).unwrap();
            assert_eq!(
                text(env, read),
                "bettercombat:weapon_attributes/axe.json 7b7d 7b7d\n\
                 minecraft:weapon_attributes/axe.json 00ff 00ff\n"
            );
            assert_eq!(marks(), before, "an answer counts nothing");
            assert_eq!(log(env), LISTED);
            numbers.push(number(env));
            // An earlier listener's.
            for resource in &kept {
                stays_closed(env, resource, "another listener's file");
            }
            probe(env, "first", &map).unwrap()
        });
        assert_eq!(log(env), "end\n");
        stays_closed(env, &first, "after the listener");
        kept.push(first);
    }
    assert!(0 < numbers[0] && numbers[0] < numbers[1], "{numbers:?}");

    fire(firing(STARTING, Some(two_files())));
    during(env, |env| {
        takes_its_route(env, manager, "recipe", "another folder");
    });
    fire(firing(STARTING, Some(two_files())));
    during(env, |env| {
        let map = list_folder(env, manager, FOLDER).unwrap();
        let file = probe(env, "first", &map).unwrap();
        assert_eq!(log(env), LISTED);
        let refused = env
            .call_static_method(
                PROBE,
                "refusedOnAnotherThread",
                "(Ljava/lang/Object;Ljava/lang/Object;)Z",
                &[JValue::Object(manager), JValue::Object(&file)],
            )
            .unwrap()
            .z()
            .unwrap();
        assert!(refused, "another thread");
        assert_eq!(log(env), "", "another thread reached the runtime");
        // Its other members stay the route's, which knows no such object.
        let before = marks();
        let why = probe(env, "pack", &file).unwrap_err();
        assert!(why.contains(&format!("unlinked {RESOURCE}")), "{why}");
        assert_ne!(marks(), before);
        stays_closed(env, &file, "after an unlinked member was refused");
    });
    assert_eq!(log(env), "end\n");
}

/// A listener that throws or unwinds ends its window too.
fn ends(env: &mut JNIEnv, manager: &JObject) {
    let mut kept = None;
    fire(firing(STARTING, Some(two_files())));
    during(env, |env| {
        let map = list_folder(env, manager, FOLDER).unwrap();
        kept = Some(probe(env, "first", &map).unwrap());
        env.throw_new("java/lang/IllegalStateException", "the listener's own")
            .unwrap();
    });
    assert!(env.exception_check().unwrap(), "the exception is kept");
    let why = crate::java_error(env);
    assert!(why.contains("the listener's own"), "{why}");
    assert_eq!(log(env), format!("{LISTED}end\n"));
    stays_closed(env, &kept.take().unwrap(), "after an exception");

    fire(firing(STARTING, Some(two_files())));
    let unwound = catch_unwind(AssertUnwindSafe(|| {
        during(env, |env| {
            let map = list_folder(env, manager, FOLDER).unwrap();
            kept = Some(probe(env, "first", &map).unwrap());
            panic!("a panic in a listener's crossing");
        });
    }));
    assert!(unwound.is_err());
    assert_eq!(log(env), format!("{LISTED}end\n"));
    assert!(with(|s| s.weapon_window.is_none()));
    stays_closed(env, &kept.unwrap(), "after an unwind");

    // The runtime is not asked to end what it never began.
    during(env, |_| ());
    assert_eq!(log(env), "");
}

fn refuses(env: &mut JNIEnv, manager: &JObject) {
    fire(firing(STARTING, Some(two_files())));
    during(env, |env| {
        let map = list_folder(env, manager, FOLDER).unwrap();
        let file = probe(env, "first", &map).unwrap();
        log(env);

        // An unknown caller takes the counted route. This can invalidate the first list.
        next(env, "null", manager);
        let before = marks();
        let answer = list_folder(env, manager, FOLDER);
        assert!(not_listed(env, answer));
        assert_ne!(marks(), before, "null is counted by the route");
        assert_eq!(log(env), LISTED);
        stays_closed(env, &file, "after an unanswered list call");
        next(env, "answer", manager);
    });
    assert_eq!(log(env), "end\n");

    fire(firing(STARTING, Some(two_files())));
    during(env, |env| {
        let map = list_folder(env, manager, FOLDER).unwrap();
        let file = probe(env, "first", &map).unwrap();
        assert_eq!(log(env), LISTED);
        next(env, "throw", manager);
        let before = marks();
        let why = list_folder(env, manager, FOLDER).unwrap_err();
        assert!(why.contains("thrown by the selector"), "{why}");
        assert_eq!(marks(), before, "the selector's own exception");
        assert_eq!(log(env), LISTED);

        next(env, "count", manager);
        let why = list_folder(env, manager, FOLDER).unwrap_err();
        assert!(why.contains("weapon files"), "{why}");
        assert_eq!(log(env), format!("{LISTED}end\n"));
        stays_closed(env, &file, "after a counted call");
        next(env, "answer", manager);
    });
    log(env);

    // The listener can catch a refused reload and keep both Java objects. Neither
    // can be used to read the previous pack contents after that point.
    fire(firing(STARTING, Some(two_files())));
    during(env, |env| {
        let map = list_folder(env, manager, FOLDER).unwrap();
        let file = probe(env, "first", &map).unwrap();
        assert_eq!(log(env), LISTED);
        let reload = MethodRef {
            owner: "net/minecraft/server/MinecraftServer".into(),
            name: "reloadResources".into(),
            descriptor: "(Ljava/util/Collection;)Ljava/util/concurrent/CompletableFuture;".into(),
        };
        with(|s| {
            s.backend
                .host()
                .note_unanswered_world_call(&reload, None, &[])
        });
        takes_its_route(env, manager, FOLDER, "manager retained after a reload");
        stays_closed(env, &file, "resource retained after a reload");
    });
    assert_eq!(log(env), "end\n");

    // An inline task on the dispatch thread is refused before dispatch_checked
    // has a receiver. Catch that refusal, then try both retained objects again.
    fire(firing(STARTING, Some(two_files())));
    during(env, |env| {
        let map = list_folder(env, manager, FOLDER).unwrap();
        let file = probe(env, "first", &map).unwrap();
        assert_eq!(log(env), LISTED);
        let server = retrying(env, |s, env| {
            s.encode_value(
                env,
                Value::Host(HostRef::new(HostKind::GameSingleton, SERVER_KEY)),
                "Lnet/minecraft/server/MinecraftServer;",
            )
        })
        .unwrap();
        let packs = env.new_object("java/util/ArrayList", "()V", &[]).unwrap();
        let sid = active_session_id();
        assert!(enter_task_window(
            sid,
            22,
            vec!["demo".into()],
            "starting".into(),
            "inline".into()
        ));
        let reload = env.call_method(
            &server,
            "reloadResources",
            "(Ljava/util/Collection;)Ljava/util/concurrent/CompletableFuture;",
            &[JValue::Object(&packs)],
        );
        assert!(reload.is_err());
        let why = crate::java_error(env);
        exit_task_window(sid, 22).unwrap();
        assert!(why.contains("bridge call from mod thread"), "{why}");
        assert!(with(|s| s.backend.host().starting_weapon_files().is_none()));
        takes_its_route(env, manager, FOLDER, "task reload");
        stays_closed(env, &file, "task reload");
    });
    assert_eq!(log(env), "end\n");

    // The same event without files, and files under another event.
    for other in [
        firing(STARTING, None),
        firing(GameEvent::ServerStarted, Some(two_files())),
    ] {
        fire(other);
        during(env, |env| {
            takes_its_route(env, manager, FOLDER, "no starting snapshot")
        });
    }
    fire(firing(
        STARTING,
        Some(vec![("a:recipe/b.json".to_owned(), Vec::new())].into()),
    ));
    during(env, |env| {
        takes_its_route(env, manager, FOLDER, "a file of another folder")
    });

    fire(firing(STARTING, Some(two_files())));
    during(env, |env| {
        let map = list_folder(env, manager, FOLDER).unwrap();
        let file = probe(env, "first", &map).unwrap();
        log(env);
        with(|s| s.backend.host().install_game_mixins(GameMixins::Pending));
        takes_its_route(env, manager, FOLDER, "the Mixins are not known");
        stays_closed(env, &file, "the Mixins are not known");
        with(|s| s.backend.host().install_game_mixins(GameMixins::Absent));
        stays_closed(
            env,
            &file,
            "settling the selection cannot undo a refused call",
        );

        // The next server, with the firing put back: only the server is another one.
        with(|s| s.start_server(false)).unwrap();
        fire(firing(STARTING, Some(two_files())));
        takes_its_route(env, manager, FOLDER, "the last server's manager");
        stays_closed(env, &file, "the last server's file");
    });
    assert_eq!(log(env), "end\n");
}

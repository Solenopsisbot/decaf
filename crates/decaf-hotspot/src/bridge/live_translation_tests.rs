//! Which arguments `getString()` prints, on HotSpot behind the pinned shims. The template is the
//! test's: `horizon-native-java`'s `server_language` tests decide when a launch has one.
use super::*;

const KEY: &str = "demo.name";
const FACTORY: &str =
    "(Ljava/lang/String;[Ljava/lang/Object;)Lnet/minecraft/network/chat/MutableComponent;";
const FALLBACK: &str = "(Ljava/lang/String;Ljava/lang/String;[Ljava/lang/Object;)Lnet/minecraft/network/chat/MutableComponent;";

fn member(owner: &str, name: &str, descriptor: &str) -> MethodRef {
    MethodRef {
        owner: owner.into(),
        name: name.into(),
        descriptor: descriptor.into(),
    }
}

#[test]
fn only_the_factory_and_get_string_leave_a_component_open() {
    assert!(makes(&member(COMPONENT, "translatable", FACTORY)));
    for owner in [COMPONENT, MUTABLE] {
        assert!(reads(&member(owner, "getString", "()Ljava/lang/String;")));
    }
    let returns = "Lnet/minecraft/network/chat/MutableComponent;";
    for other in [
        // It writes into the caller's array.
        member(COMPONENT, "translatableEscape", FACTORY),
        member(COMPONENT, "translatableWithFallback", FALLBACK),
        member(
            COMPONENT,
            "translatable",
            &format!("(Ljava/lang/String;){returns}"),
        ),
        member(MUTABLE, "copy", &format!("(){returns}")),
        member(COMPONENT, "getString", "(I)Ljava/lang/String;"),
        member(MUTABLE, "toString", "()Ljava/lang/String;"),
        member("demo/Text", "getString", "()Ljava/lang/String;"),
    ] {
        assert!(!makes(&other) && !reads(&other), "{other:?}");
    }
}

/// The caller a native sees, called from the code running now.
fn caller() -> u64 {
    native_body(|| CALLS.get().caller)
}

#[test]
fn only_the_run_that_calls_a_native_is_its_caller() {
    assert_eq!(caller(), 0);
    let first = mod_call(caller);
    let second = mod_call(|| {
        let outer = caller();
        assert_eq!(caller(), outer);
        native_body(|| {
            // What the native calls back, without a run of its own and with one.
            assert_eq!(caller(), 0);
            let inner = mod_call(caller);
            assert!(inner > outer);
            assert_eq!(CALLS.get().caller, outer);
        });
        // The host called from here without a native of ours, too.
        assert_ne!(mod_call(caller), outer);
        assert_eq!(std::thread::spawn(caller).join().unwrap(), 0);
        assert_eq!(caller(), outer);
        outer
    });
    assert!(first > 0 && second > first);
    assert_eq!(caller(), 0);
}

#[test]
fn every_end_of_a_run_is_a_return() {
    let returns = || RETURNS.load(Ordering::Acquire);
    let inside = mod_call(returns);
    assert!(returns() > inside);
    let mut inside = 0;
    let failed: Result<(), ()> = mod_call(|| {
        inside = returns();
        Err(())
    });
    assert!(failed.is_err() && returns() > inside);
    let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        mod_call(|| {
            inside = returns();
            native_body(|| {
                if inside > 0 {
                    panic!("in a native");
                }
            })
        })
    }));
    assert!(panicked.is_err() && returns() > inside);
    assert_eq!((CALLS.get().running, caller()), (0, 0));
    // A task window that closes, whether or not it was open.
    let before = returns();
    assert!(exit_task_window(0, 0).is_none());
    assert!(returns() > before);
}

fn string<'l>(env: &mut JNIEnv<'l>, text: &str) -> JObject<'l> {
    env.new_string(text).unwrap().into()
}

fn number<'l>(env: &mut JNIEnv<'l>) -> JObject<'l> {
    env.new_object("java/lang/Integer", "(I)V", &[JValue::Int(7)])
        .unwrap()
}

fn array<'l>(env: &mut JNIEnv<'l>, items: &[&JObject]) -> JObjectArray<'l> {
    let made = env
        .new_object_array(items.len() as i32, "java/lang/Object", JObject::null())
        .unwrap();
    for (index, item) in (0..).zip(items) {
        env.set_object_array_element(&made, index, item).unwrap();
    }
    made
}

fn store(env: &mut JNIEnv, array: &JObjectArray, text: &str) {
    let text = string(env, text);
    env.set_object_array_element(array, 0, &text).unwrap();
}

fn factory<'l>(env: &mut JNIEnv<'l>, name: &str, args: &JObjectArray) -> JObject<'l> {
    let key = string(env, KEY);
    env.call_static_method(
        COMPONENT,
        name,
        FACTORY,
        &[JValue::Object(&key), JValue::Object(args)],
    )
    .unwrap()
    .l()
    .unwrap()
}

fn translatable<'l>(env: &mut JNIEnv<'l>, args: &JObjectArray) -> JObject<'l> {
    factory(env, "translatable", args)
}

/// `getString()`, or `None` when the call was counted and its answer refused.
fn read(env: &mut JNIEnv, component: &JObject) -> Option<String> {
    let before = with(|s| s.unknown_count());
    let answer = env
        .call_method(component, "getString", "()Ljava/lang/String;", &[])
        .and_then(|answer| answer.l());
    let counted = with(|s| s.unknown_count()) - before;
    match answer {
        Ok(text) => {
            assert_eq!(counted, 0);
            Some(string_value(env, <&JString>::from(&text)).unwrap())
        }
        Err(_) => {
            env.exception_clear().unwrap();
            assert!(counted > 0);
            None
        }
    }
}

fn is(env: &mut JNIEnv, component: &JObject, text: &str) {
    assert_eq!(read(env, component).as_deref(), Some(text));
}

fn known_texts(env: &mut JNIEnv) {
    let (a, seven, null) = (string(env, "A"), number(env), JObject::null());
    // `MinecraftConfigEnvironment.translate(key, args)`: made and read at once.
    let args = array(env, &[&a]);
    let jei = translatable(env, &args);
    is(env, &jei, "Name: A");

    // A store before the first read shows, and none after it does.
    let args = array(env, &[&a]);
    let changed = translatable(env, &args);
    store(env, &args, "B");
    is(env, &changed, "Name: B");
    store(env, &args, "C");
    is(env, &changed, "Name: B");
    env.set_object_array_element(&args, 0, &seven).unwrap();
    is(env, &changed, "Name: B");
    // The game has read it, so no later call can change that.
    let _ = env.call_method(&changed, "toString", "()Ljava/lang/String;", &[]);
    let _ = env.exception_clear();
    is(env, &changed, "Name: B");

    // What the array held when the component was made does not matter.
    let args = array(env, &[&null]);
    let late = translatable(env, &args);
    store(env, &args, "D");
    is(env, &late, "Name: D");

    // Two components of one array, each with its own first read.
    let args = array(env, &[&a]);
    let (first, second) = (translatable(env, &args), translatable(env, &args));
    is(env, &first, "Name: A");
    store(env, &args, "E");
    is(env, &second, "Name: E");
    is(env, &first, "Name: A");
}

/// What closes a component between the factory and its first read.
type Between = for<'l, 'a> fn(&mut JNIEnv<'l>, &JObject<'a>);

fn unknown_texts(env: &mut JNIEnv) {
    let (a, seven, null) = (string(env, "A"), number(env), JObject::null());
    let inner_args = array(env, &[&a]);
    let inner = translatable(env, &inner_args);
    for items in [
        vec![&null],
        vec![&seven],
        vec![&inner],
        // Also when the template does not name the other one.
        vec![&a, &seven],
        vec![&a, &null],
        vec![],
    ] {
        let args = array(env, &items);
        let component = translatable(env, &args);
        assert_eq!(read(env, &component), None);
        // The game's first read is over, so the array says nothing any more.
        for index in 0..items.len() as i32 {
            env.set_object_array_element(&args, index, &a).unwrap();
        }
        assert_eq!(read(env, &component), None);
    }

    // The outer component prints the inner one, so the inner one's first read is over too.
    let inner = translatable(env, &inner_args);
    let args = array(env, &[&inner]);
    let outer = translatable(env, &args);
    assert_eq!(read(env, &outer), None);
    assert_eq!(read(env, &inner), None);
    // The same when the array got it after the outer one was made.
    let inner = translatable(env, &inner_args);
    let args = array(env, &[&a]);
    let outer = translatable(env, &args);
    env.set_object_array_element(&args, 0, &inner).unwrap();
    assert_eq!(read(env, &outer), None);
    assert_eq!(read(env, &inner), None);

    let between: [Between; 5] = [
        |env, component| {
            let _ = env.call_method(component, "toString", "()Ljava/lang/String;", &[]);
        },
        |env, component| {
            let copy = "()Lnet/minecraft/network/chat/MutableComponent;";
            let copy = env
                .call_method(component, "copy", copy, &[])
                .unwrap()
                .l()
                .unwrap();
            assert_eq!(read(env, &copy), None);
        },
        |env, _| {
            let text = string(env, "other");
            let literal = "(Ljava/lang/String;)Lnet/minecraft/network/chat/MutableComponent;";
            env.call_static_method(COMPONENT, "literal", literal, &[JValue::Object(&text)])
                .unwrap();
        },
        // Paths that enter no route.
        |_, _| note_fast_call(),
        |_, _| with(|s| s.refusals.push("another thread's".into())),
    ];
    for (index, between) in between.into_iter().enumerate() {
        let args = array(env, &[&a]);
        let component = translatable(env, &args);
        between(env, &component);
        let _ = env.exception_clear();
        assert_eq!(read(env, &component), None, "{index}");
    }

    let args = array(env, &[&a]);
    let escaped = factory(env, "translatableEscape", &args);
    assert_eq!(read(env, &escaped), None);
    let key = string(env, KEY);
    let fallback = env
        .call_static_method(
            COMPONENT,
            "translatableWithFallback",
            FALLBACK,
            &[
                JValue::Object(&key),
                JValue::Object(&a),
                JValue::Object(&args),
            ],
        )
        .unwrap()
        .l()
        .unwrap();
    assert_eq!(read(env, &fallback), None);

    // Arguments can grow after the factory. Avoid decoding an unbounded String.
    let many = array(env, &[&a; MAX_ARGUMENTS as usize + 1]);
    let oversized = translatable(env, &many);
    assert_eq!(read(env, &oversized), None);
    let changed = array(env, &[&a]);
    let oversized = translatable(env, &changed);
    store(env, &changed, &"x".repeat(MAX_ARGUMENT_BYTES + 1));
    assert_eq!(read(env, &oversized), None);

    // Only so many arrays are held.
    let made: Vec<JObject> = (0..=MAX_OPEN).map(|_| translatable(env, &args)).collect();
    is(env, &made[MAX_OPEN], "Name: A");
    is(env, &made[1], "Name: A");
    assert_eq!(read(env, &made[0]), None);

    // A launch whose language is unknown, at the first read and at a later one.
    let component = translatable(env, &args);
    let template = with(|s| s.translations.template.take());
    assert_eq!(read(env, &component), None);
    with(|s| s.translations.template = template);
    assert_eq!(read(env, &component), None);
    let component = translatable(env, &args);
    is(env, &component, "Name: A");
    let template = with(|s| s.translations.template.take());
    assert_eq!(read(env, &component), None);
    with(|s| s.translations.template = template);

    // Restoring a language with different text cannot reuse a previous expansion.
    with(|s| s.translations.template = Some("Other: %s".into()));
    assert_eq!(read(env, &component), None);
    with(|s| s.translations.template = Some("Name: %s".into()));

    // The text leaves with the component's handle.
    let component = translatable(env, &args);
    is(env, &component, "Name: A");
    with(|s| {
        let value = s
            .decode_value(env, &component, "Ljava/lang/Object;")
            .unwrap();
        let id = s.handles.id(&value).unwrap();
        assert!(s.translations.texts.contains_key(&id));
        s.handle_released(id);
        assert!(!s.translations.texts.contains_key(&id));
    });
}

/// A native's body, as `Bridge.call` runs one that calls Java back.
fn native<'l>(env: &mut JNIEnv<'l>, body: impl FnOnce(&mut JNIEnv<'l>)) {
    let mut ended = false;
    decaf_hotspot::native::boundary(env, (), |env| {
        body(env);
        ended = true;
    });
    // `boundary` turns a panic into a Java exception.
    assert!(ended);
}

/// Whoever ran mod code may print what it returned: no later store may show, and `getString()`
/// is counted. Between the factory and the read the bridge sees no call here.
fn returned_texts(env: &mut JNIEnv) {
    let a = string(env, "A");
    let args = array(env, &[&a]);

    // Two listeners of one firing, or two tasks: one returns it, the next one reads.
    let made = mod_call(|| translatable(env, &args));
    let text = mod_call(|| {
        store(env, &args, "B");
        read(env, &made)
    });
    assert_eq!(text, None);

    // The first one threw after it stored the component somewhere.
    let mut made = None;
    let threw = mod_call(|| {
        made = Some(translatable(env, &args));
        env.throw_new("java/lang/IllegalStateException", "the mod's own")
            .unwrap();
        Err::<(), ()>(())
    });
    assert!(threw.is_err());
    env.exception_clear().unwrap();
    assert_eq!(mod_call(|| read(env, &made.unwrap())), None);

    // Code that runs in no known run holds nothing.
    let made = translatable(env, &args);
    assert_eq!(read(env, &made), None);

    mod_call(|| {
        // A callback inside a native returns it: a supplier the game asks for its text.
        let mut made = None;
        native(env, |env| {
            made = Some(mod_call(|| translatable(env, &args)));
        });
        store(env, &args, "C");
        assert_eq!(read(env, &made.unwrap()), None);

        // Two callbacks of one native that starts them as no run.
        let (mut made, mut text) = (None, Some("unread".to_owned()));
        native(env, |env| made = Some(translatable(env, &args)));
        assert_eq!(read(env, &made.unwrap()), None);
        native(env, |env| {
            let made = translatable(env, &args);
            store(env, &args, "D");
            text = read(env, &made);
        });
        assert_eq!(text, None);

        // Made here, returned by a callback.
        let made = translatable(env, &args);
        native(env, |_| mod_call(|| ()));
        store(env, &args, "E");
        assert_eq!(read(env, &made), None);

        // Made here, read by a callback, and unknown here from then on.
        let made = translatable(env, &args);
        let mut text = Some("unread".to_owned());
        native(env, |env| text = mod_call(|| read(env, &made)));
        assert_eq!(text, None);
        assert_eq!(read(env, &made), None);

        // Made here, returned by a task on another thread.
        let made = translatable(env, &args);
        std::thread::spawn(|| assert!(exit_task_window(0, 0).is_none()))
            .join()
            .unwrap();
        store(env, &args, "F");
        assert_eq!(read(env, &made), None);

        // JEI's shape in a callback. The first read is over, so its text stays known outside.
        let (mut made, mut text) = (None, None);
        native(env, |env| {
            mod_call(|| {
                let component = translatable(env, &args);
                text = read(env, &component);
                made = Some(component);
            });
        });
        assert_eq!(text.as_deref(), Some("Name: F"));
        store(env, &args, "G");
        is(env, &made.unwrap(), "Name: F");
    });
}

#[test]
#[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
fn get_string_reads_the_live_array_once() {
    use crate::vm::{Vm, VmConfig};
    use std::process::Command;

    let (Ok(shims), Ok(cp)) = (
        std::env::var("DECAF_MODMETA_SHIMS"),
        std::env::var("DECAF_FABRIC_CP"),
    ) else {
        crate::test_skip::skip_missing(
            "get_string_reads_the_live_array_once",
            "needs DECAF_MODMETA_SHIMS and DECAF_FABRIC_CP",
            &["DECAF_REQUIRE_MODMETA"],
        );
        return;
    };
    // One HotSpot VM per process.
    if std::env::var_os("DECAF_LIVE_TRANSLATION_CHILD").is_none() {
        let path = module_path!().split_once("::").unwrap().1;
        let output = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                &format!("{path}::get_string_reads_the_live_array_once"),
                "--include-ignored",
                "--nocapture",
            ])
            .env("DECAF_LIVE_TRANSLATION_CHILD", "1")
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
    let cp = std::iter::once(format!("{shims}/shims.jar"))
        .chain(
            cp.split(':')
                .filter(|s| !s.is_empty() && !s.ends_with("shims-fabric.jar"))
                .map(str::to_owned),
        )
        .collect::<Vec<_>>()
        .join(":");
    let vm = Vm::create(&VmConfig::from_env(&cp).unwrap()).unwrap();
    let mut attachment = vm.attach().unwrap();
    // SAFETY: all JNI references are scoped to this attachment.
    let mut env = unsafe { attachment.raw_env() };
    let result = scope(&mut env, |env| {
        crate::sandbox::register(env)?;
        let _session = install(State::try_new(StdHost::with_counted_history(), facts)?);
        with(|s| s.translations.template = Some("Name: %s".into()));
        mod_call(|| known_texts(env));
        mod_call(|| unknown_texts(env));
        returned_texts(env);
        Ok(())
    });
    attachment.detach().unwrap();
    // SAFETY: the only attachment has detached.
    unsafe { vm.destroy() }.unwrap();
    result.unwrap();
}

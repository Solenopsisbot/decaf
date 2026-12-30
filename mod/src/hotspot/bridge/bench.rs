//! The Rust half of the Java bridge fixture and crossing benchmark.
use super::{Fail, Installation, RouteKind, RouteSpec, State, access, install, lanes, with};
use crate::hotspot::facts::{Facts, Shim};
use crate::runtime::{Host, HostKind, HostRef, MethodRef, StdHost, Value, posted_event};
use jni::JNIEnv;
use jni::objects::{JClass, JDoubleArray, JLongArray, JObject, JStaticMethodID, JValue};
use jni::sys::{jdoubleArray, jint};
use serde_json::{Value as Json, json};

const PROBE: &str = "decaf/rt/BridgeProbe";
const FORGE_BUS: &str = "net/minecraftforge/eventbus/api/IEventBus";

fn route(owner: &str, name: &str, descriptor: &str, kind: RouteKind) -> RouteSpec {
    RouteSpec {
        kind,
        member: MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        },
    }
}

fn setup<'local>(env: &mut JNIEnv<'local>) -> Result<(Installation, JLongArray<'local>), String> {
    let mut host = StdHost::with_counted_history();
    let list = host
        .invoke(
            &route(
                "java/util/Collections",
                "singletonList",
                "(Ljava/lang/Object;)Ljava/util/List;",
                RouteKind::Static,
            )
            .member,
            &[Value::Ref(None)],
        )
        .map_err(|e| e.to_string())?;
    let virtual_ = RouteKind::Virtual;
    let table = [
        route("net/minecraft/core/BlockPos", "getX", "()I", virtual_),
        route(
            "net/minecraft/core/Registry",
            "containsKey",
            "(Lnet/minecraft/resources/Identifier;)Z",
            virtual_,
        ),
        route(
            FORGE_BUS,
            "post",
            "(Lnet/minecraftforge/eventbus/api/Event;)Z",
            virtual_,
        ),
        route("java/util/List", "size", "()I", virtual_),
        route(
            "net/minecraft/server/level/ServerLevel",
            "missingInt",
            "()I",
            RouteKind::Static,
        ),
        route(
            "net/minecraft/server/level/ServerLevel",
            "missingReference",
            "()Ljava/util/List;",
            RouteKind::Static,
        ),
        route(
            "net/minecraft/resources/Identifier",
            "fromNamespaceAndPath",
            "(Ljava/lang/String;Ljava/lang/String;)Lnet/minecraft/resources/Identifier;",
            RouteKind::Static,
        ),
        route("probe/ExternalChild", "<init>", "()V", RouteKind::Virtual),
        // Read by the `EnvType` fixture's initializer while the state is borrowed.
        route(
            "probe/External",
            "unknownStatic",
            "Ljava/lang/Object;",
            RouteKind::StaticField,
        ),
        // The declaration behind the inherited-call benchmark's lane stub. A mod's
        // `BlockPos.getX()` aliases it to the answered route in row 0.
        route("net/minecraft/core/Vec3i", "getX", "()I", virtual_),
        // A static declaration an inherited call aliases; nothing models it.
        route(
            "net/minecraft/core/Vec3i",
            "staticX",
            "()I",
            RouteKind::Static,
        ),
        // A registration whose model keeps its listener, and the call that gives it back.
        route(
            "net/fabricmc/fabric/api/event/lifecycle/v1/ServerTickEvents",
            "register",
            "(Ljava/util/function/Consumer;)V",
            RouteKind::Static,
        ),
        route(
            "net/neoforged/bus/api/IEventBus",
            "unregister",
            "(Ljava/lang/Object;)V",
            RouteKind::Virtual,
        ),
        // A game model the fixture calls from Rust through the session.
        route(
            "net/minecraft/network/chat/Component",
            "literal",
            "(Ljava/lang/String;)Lnet/minecraft/network/chat/MutableComponent;",
            RouteKind::Static,
        ),
        // A protected declaration an inherited call aliases (`ProtectedStub`).
        route("decaf/rt/ProtectedStub", "getX", "()I", virtual_),
        // NeoForge's attachment builder keeps a handler, and replaces it on a later call.
        route(
            "net/neoforged/neoforge/attachment/AttachmentType$Builder",
            "copyHandler",
            "(Lnet/neoforged/neoforge/attachment/IAttachmentCopyHandler;)Lnet/neoforged/neoforge/attachment/AttachmentType$Builder;",
            virtual_,
        ),
        // A stored field's String (one object per receiver) and a built one (new each call).
        route(
            "net/minecraft/resources/Identifier",
            "getPath",
            "()Ljava/lang/String;",
            virtual_,
        ),
        route(
            "net/minecraft/resources/Identifier",
            "toString",
            "()Ljava/lang/String;",
            virtual_,
        ),
    ];
    let mut facts = Facts::default();
    facts.set_full_surface_digest(
        "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
    );
    // Return the Identifier through a Java stub the fixture can instantiate.
    facts.insert_class("net/minecraft/resources/Identifier", Shim::default());
    facts.insert_class(
        "net/minecraft/network/chat/MutableComponent",
        Shim::default(),
    );
    // A concrete shim class that is not final: its placeholder is a generated subclass.
    facts.insert_class("net/minecraft/core/Vec3i", Shim::default());
    facts.insert_class(
        "net/fabricmc/api/EnvType",
        Shim {
            is_enum: true,
            constants: vec!["CLIENT".into(), "SERVER".into()],
            ..Shim::default()
        },
    );
    let mut state = State::try_new(host, facts)?.with_routes(table)?;
    state.backend.host_only = false;
    let handle = |kind, name| Value::Host(HostRef::new(kind, name));
    let values = [
        handle(HostKind::GameValue, "block-pos/7,2,3"),
        handle(HostKind::Registry, "2minecraft:entity_type"),
        handle(HostKind::Identifier, "minecraft:pig"),
        Value::Ref(Some(FORGE_BUS.into())),
        posted_event("bridge-probe", true),
        list,
        // The receiver that overrides the lane stub, a block position like the first.
        handle(HostKind::GameValue, "block-pos/7,2,3"),
    ];
    // The session lives as long as the fixture holds its installation; install first so
    // `install()` unconditionally resets `Bridge.IDS` before adopting the fixture's operands.
    let installation = install(state);
    let mut ids = [0; 7];
    for (i, value) in values.into_iter().enumerate() {
        let obj = env
            .call_static_method(
                PROBE,
                "root",
                "(I)Ljava/lang/Object;",
                &[JValue::Int(i as i32)],
            )
            .and_then(|v| v.l())
            .map_err(|e| e.to_string())?;
        ids[i] =
            with(|state| state.adopt(env, &obj, value)).map_err(|_| "adopt fixture operand")?;
    }
    let out = env
        .new_long_array(ids.len() as i32)
        .map_err(|e| e.to_string())?;
    env.set_long_array_region(&out, 0, &ids)
        .map_err(|e| e.to_string())?;
    Ok((installation, out))
}

// The benchmark lanes return int/boolean answers. Status values outside
// that range cross FFM as data, and Java throws after the downcall returns.
const FFM_PANIC: i64 = i64::MIN;
const FFM_REFUSED: i64 = i64::MIN + 1;

fn ffi_boundary(run: impl FnOnce() -> Result<i64, Fail>) -> i64 {
    match crate::hotspot::native::catch(run) {
        Some(Ok(answer)) => answer,
        Some(Err(fail)) => {
            super::context_refusal(&fail);
            FFM_REFUSED
        }
        None => FFM_PANIC,
    }
}

fn ffi_crossing(run: impl FnOnce() -> Result<i64, Fail>) -> i64 {
    ffi_boundary(|| {
        super::check_thread()?;
        super::check_active()?;
        run()
    })
}

extern "C" fn empty() -> i64 {
    ffi_crossing(|| Ok(0))
}

fn ffi_invoke<const N: usize>(route: i32, recv: i64, args: [i64; N]) -> i64 {
    ffi_boundary(|| {
        let answer = access(|s| lanes::invoke(s, None, route, recv, args))?;
        Ok(i64::from(i32::try_from(answer).map_err(|_| {
            Fail::Refuse("expected an int or boolean benchmark result".into())
        })?))
    })
}

extern "C" fn ffi0(route: i32, recv: i64) -> i64 {
    ffi_invoke(route, recv, [])
}

extern "C" fn ffi1(route: i32, recv: i64, arg: i64) -> i64 {
    ffi_invoke(route, recv, [arg])
}

extern "C" fn upcall(stub: Option<extern "C" fn() -> i64>) -> i64 {
    ffi_crossing(|| match stub {
        Some(stub) => Ok(stub()),
        None => Err(Fail::Refuse("missing FFM upcall stub".into())),
    })
}

fn ffi_addresses() -> [i64; 4] {
    [
        empty as *const () as i64,
        ffi0 as *const () as i64,
        ffi1 as *const () as i64,
        upcall as *const () as i64,
    ]
}

/// `BridgeProbe.upcallLoop`: nanoseconds of one native-to-Java upcall, by name
/// and with a class and method ID found once.
extern "system" fn upcall_loop(
    mut env: JNIEnv,
    _class: JClass,
    object: JObject,
    n: jint,
) -> jdoubleArray {
    // Guard the entire registered callback, outside either timed loop.
    crate::hotspot::native::boundary(&mut env, std::ptr::null_mut(), |env| {
        measure_upcalls(env, object, n)
    })
}

fn measure_upcalls(env: &mut JNIEnv, object: JObject, n: jint) -> jdoubleArray {
    let run =
        |env: &mut JNIEnv, n: i32, by_name: bool, cached: Option<(JClass, JStaticMethodID)>| {
            let start = std::time::Instant::now();
            let mut sink = 0i64;
            for _ in 0..n {
                sink += if by_name {
                    env.call_static_method(
                        "decaf/rt/Bridge",
                        "describe",
                        "(Ljava/lang/Object;)J",
                        &[JValue::Object(&object)],
                    )
                    .ok()
                    .and_then(|v| v.j().ok())
                    .unwrap_or(0)
                } else {
                    let (class, method) = cached.as_ref().expect("cached method");
                    // SAFETY: the ID is `describe` on `Bridge`, called with its exact argument type.
                    let value = unsafe {
                        env.call_static_method_unchecked(
                            class,
                            *method,
                            jni::signature::ReturnType::Primitive(jni::signature::Primitive::Long),
                            &[JValue::Object(&object).as_jni()],
                        )
                    };
                    value.ok().and_then(|v| v.j().ok()).unwrap_or(0)
                };
            }
            std::hint::black_box(sink);
            start.elapsed().as_nanos() as f64 / f64::from(n)
        };
    let named = run(env, n, true, None);
    let class = env.find_class("decaf/rt/Bridge").expect("Bridge");
    let method = env
        .get_static_method_id(&class, "describe", "(Ljava/lang/Object;)J")
        .expect("describe");
    let cached = run(env, n, false, Some((class, method)));
    let out = env.new_double_array(3).expect("double array").into_raw();
    // SAFETY: `out` is a fresh double array of length 3 and `env` is attached.
    unsafe {
        (**env.get_raw())
            .SetDoubleArrayRegion
            .expect("SetDoubleArrayRegion")(
            env.get_raw(),
            out,
            0,
            3,
            [named, cached, f64::from(n)].as_ptr(),
        );
    }
    out
}

pub(crate) fn measure(env: &mut JNIEnv, iterations: i32) -> Result<Json, String> {
    let (_session, ids) = setup(env)?;
    let addresses = ffi_addresses();
    let fn_addrs = env
        .new_long_array(addresses.len() as i32)
        .map_err(|e| e.to_string())?;
    env.set_long_array_region(&fn_addrs, 0, &addresses)
        .map_err(|e| e.to_string())?;
    let out = env
        .call_static_method(
            PROBE,
            "measure",
            "([J[JI)[D",
            &[
                JValue::Object(&ids),
                JValue::Object(&fn_addrs),
                JValue::Int(iterations),
            ],
        )
        .map_err(|_| crate::hotspot::java_error(env))?
        .l()
        .map_err(|e| e.to_string())?;
    let mut times = [0.0; 12];
    env.get_double_array_region(JDoubleArray::from(out), 0, &mut times)
        .map_err(|e| e.to_string())?;
    env.register_native_methods(
        PROBE,
        &[super::native(
            "upcallLoop",
            "(Ljava/lang/Object;I)[D",
            upcall_loop as *mut std::ffi::c_void,
        )],
    )
    .map_err(|e| format!("{e}: {}", crate::hotspot::java_error(env)))?;
    let upcall = env
        .call_static_method(
            PROBE,
            "upcallLoop",
            "(Ljava/lang/Object;I)[D",
            &[JValue::Object(&ids), JValue::Int(200_000)],
        )
        .map_err(|_| crate::hotspot::java_error(env))?
        .l()
        .map_err(|e| format!("{e}: {}", crate::hotspot::java_error(env)))?;
    let mut upcall_times = [0.0; 3];
    env.get_double_array_region(JDoubleArray::from(upcall), 0, &mut upcall_times)
        .map_err(|e| format!("{e}: {}", crate::hotspot::java_error(env)))?;
    let inherited = env
        .call_static_method(
            PROBE,
            "measureInherited",
            "([JI)[D",
            &[JValue::Object(&ids), JValue::Int(iterations)],
        )
        .map_err(|_| crate::hotspot::java_error(env))?
        .l()
        .map_err(|e| e.to_string())?;
    let mut inherited_times = [0.0; 4];
    env.get_double_array_region(JDoubleArray::from(inherited), 0, &mut inherited_times)
        .map_err(|e| e.to_string())?;
    Ok(with(|s| {
        json!({
            "iterations": iterations,
            "cases": ["empty", "BlockPos.getX", "Registry.containsKey", "IEventBus.post", "List.size"],
            "jni_ns": &times[0..5], "ffm_ns": &times[5..10],
            "ffm_critical_empty_ns": times[10], "ffm_upcall_round_trip_empty_ns": times[11],
            "inherited_cases": ["cached handle", "lane stub called directly",
                "lane stub through the linked adapter", "lane stub through the legacy adapter"],
            "inherited_ns": inherited_times,
            "upcall_cases": ["Bridge.describe by name", "Bridge.describe with a cached method ID"],
            "upcall_ns": &upcall_times[0..2],
            "host_calls": s.backend.host_calls,
            "counted": s.backend.host().unknown_host_call_count(),
            "posted": s.backend.host().posted_event_count(),
        })
    }))
}

fn setup_shapes<'local>(
    env: &mut JNIEnv<'local>,
) -> Result<(Installation, JLongArray<'local>), String> {
    let mut host = StdHost::with_counted_history();
    let virtual_ = RouteKind::Virtual;
    let static_ = RouteKind::Static;
    let mut table = vec![
        // 0: No argument, primitive return
        route("net/minecraft/core/BlockPos", "getX", "()I", virtual_),
        // 1: Primitives (3 int args -> int)
        route("java/util/Objects", "checkFromToIndex", "(III)I", static_),
        // 2: Primitives (3 long args -> long)
        route("java/util/Objects", "checkFromToIndex", "(JJJ)J", static_),
        // 3: One object arg, primitive return
        route(
            "net/minecraft/core/Registry",
            "containsKey",
            "(Lnet/minecraft/resources/Identifier;)Z",
            virtual_,
        ),
        // 4: Several objects (2 object args -> boolean)
        route(
            "java/util/Objects",
            "equals",
            "(Ljava/lang/Object;Ljava/lang/Object;)Z",
            static_,
        ),
        // 5: Several objects (receiver + 2 object args -> existing object)
        route(
            "java/util/Map",
            "getOrDefault",
            "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;",
            virtual_,
        ),
        // 6: Returned object (cached stored String)
        route(
            "net/minecraft/resources/Identifier",
            "getPath",
            "()Ljava/lang/String;",
            virtual_,
        ),
        // 7: Returned object (newly minted shim object)
        route(
            "net/minecraft/resources/Identifier",
            "fromNamespaceAndPath",
            "(Ljava/lang/String;Ljava/lang/String;)Lnet/minecraft/resources/Identifier;",
            static_,
        ),
        // 8: Fast-route hit (Optionull.mapOrDefault) and fast-route table padding below
        route(
            "net/minecraft/Optionull",
            "mapOrDefault",
            "(Ljava/lang/Object;Ljava/util/function/Function;Ljava/lang/Object;)Ljava/lang/Object;",
            static_,
        ),
        route(
            "net/minecraft/util/Util",
            "make",
            "(Ljava/util/function/Supplier;)Ljava/lang/Object;",
            static_,
        ),
        route(
            "net/minecraft/util/Util",
            "make",
            "(Ljava/lang/Object;Ljava/util/function/Consumer;)Ljava/lang/Object;",
            static_,
        ),
    ];
    // Populate realistic FAST_ROUTES entries (ListTag + CompoundTag = 31 more -> 34 total)
    // so FAST_ROUTES lookup reflects a real Fabric session.
    for &(name, desc, _) in super::LIST_TAG_OPS {
        table.push(route(super::LIST_TAG, name, desc, virtual_));
    }
    for &(name, desc, _) in super::COMPOUND_TAG_OPS {
        table.push(route(super::COMPOUND_TAG, name, desc, virtual_));
    }

    let handle = |kind, name: &str| Value::Host(HostRef::new(kind, name));
    let mut values: Vec<Value> = Vec::new();
    // Indices 0..8: 8 distinct BlockPos handles
    for i in 1..=8 {
        values.push(handle(HostKind::GameValue, &format!("block-pos/{i},2,3")));
    }
    // Index 8: Registry
    values.push(handle(HostKind::Registry, "2minecraft:entity_type"));
    // Indices 9..16: 7 distinct Identifier handles (1 registry + 7 ids = 8 total objects)
    let id_names = [
        "minecraft:pig",
        "minecraft:cow",
        "minecraft:sheep",
        "minecraft:chicken",
        "minecraft:wolf",
        "minecraft:cat",
        "minecraft:fox",
    ];
    for name in id_names {
        values.push(handle(HostKind::Identifier, name));
    }
    // Index 16: singletonMap(minecraft:pig, block-pos/1,2,3)
    let map_val = host
        .invoke(
            &route(
                "java/util/Collections",
                "singletonMap",
                "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/util/Map;",
                static_,
            )
            .member,
            &[values[9].clone(), values[0].clone()],
        )
        .map_err(|e| e.to_string())?;
    values.push(map_val);

    let mut facts = Facts::default();
    facts.set_full_surface_digest(
        "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
    );
    facts.insert_class("net/minecraft/resources/Identifier", Shim::default());
    facts.insert_class("net/minecraft/core/Vec3i", Shim::default());

    let mut state = State::try_new(host, facts)?.with_routes(table)?;
    state.backend.host_only = false;
    let installation = install(state);
    let mut ids = vec![0i64; values.len()];
    for (i, value) in values.into_iter().enumerate() {
        let obj = env
            .call_static_method(
                PROBE,
                "shapeRoot",
                "(I)Ljava/lang/Object;",
                &[JValue::Int(i as i32)],
            )
            .and_then(|v| v.l())
            .map_err(|e| e.to_string())?;
        ids[i] =
            with(|state| state.adopt(env, &obj, value)).map_err(|_| "adopt shape bench operand")?;
    }
    let out = env
        .new_long_array(ids.len() as i32)
        .map_err(|e| e.to_string())?;
    env.set_long_array_region(&out, 0, &ids)
        .map_err(|e| e.to_string())?;
    Ok((installation, out))
}

/// Micro-benchmark of one shim crossing for each shape (no argument, primitives, one object,
/// several objects, a returned object) across both boxed and lane ABIs and 1-2 vs 8-object
/// working sets, runnable without the game jar or pack.
pub(crate) fn measure_shapes(env: &mut JNIEnv, iterations: i32) -> Result<Json, String> {
    let (_session, ids) = setup_shapes(env)?;
    let out = env
        .call_static_method(
            PROBE,
            "measureShapes",
            "([JI)[D",
            &[JValue::Object(&ids), JValue::Int(iterations)],
        )
        .map_err(|_| crate::hotspot::java_error(env))?
        .l()
        .map_err(|e| e.to_string())?;
    let mut times = [0.0; 23];
    env.get_double_array_region(JDoubleArray::from(out), 0, &mut times)
        .map_err(|e| e.to_string())?;
    let names = [
        "no_arg_boxed_1obj",
        "no_arg_boxed_8obj",
        "no_arg_lane_1obj",
        "no_arg_lane_8obj",
        "no_arg_lane_cached",
        "prim_3int_boxed",
        "prim_3int_lane",
        "prim_3long_boxed",
        "prim_3long_lane",
        "one_obj_boxed_2obj",
        "one_obj_boxed_8obj",
        "one_obj_lane_2obj",
        "one_obj_lane_8obj",
        "two_obj_boxed_2obj",
        "two_obj_boxed_7obj",
        "two_obj_lane_2obj",
        "two_obj_lane_7obj",
        "three_obj_ret_existing_boxed",
        "three_obj_ret_existing_lane",
        "ret_stored_str_boxed",
        "ret_stored_str_lane",
        "ret_new_obj_boxed",
        "ret_new_obj_lane",
    ];
    let mut map = serde_json::Map::new();
    for (name, ns) in names.iter().zip(times) {
        map.insert((*name).into(), json!((ns * 10.0).round() / 10.0));
    }
    Ok(with(|s| {
        json!({
            "iterations": iterations,
            "fast_routes": super::fast_route_count(),
            "shapes_ns": map,
            "host_calls": s.backend.host_calls,
            "counted": s.backend.host().unknown_host_call_count(),
            "refusals": s.refusals.len(),
        })
    }))
}

//! The Rust half of the Java bridge fixture and crossing benchmark.
use super::{Fail, Installation, RouteKind, RouteSpec, State, access, install, lanes, with};
use crate::facts::{Facts, Shim};
use horizon_native_java::{Host, HostKind, HostRef, MethodRef, StdHost, Value, posted_event};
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
    match decaf_hotspot::native::catch(run) {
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
    decaf_hotspot::native::boundary(&mut env, std::ptr::null_mut(), |env| {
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
        .map_err(|_| crate::java_error(env))?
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
    .map_err(|e| format!("{e}: {}", crate::java_error(env)))?;
    let upcall = env
        .call_static_method(
            PROBE,
            "upcallLoop",
            "(Ljava/lang/Object;I)[D",
            &[JValue::Object(&ids), JValue::Int(200_000)],
        )
        .map_err(|_| crate::java_error(env))?
        .l()
        .map_err(|e| format!("{e}: {}", crate::java_error(env)))?;
    let mut upcall_times = [0.0; 3];
    env.get_double_array_region(JDoubleArray::from(upcall), 0, &mut upcall_times)
        .map_err(|e| format!("{e}: {}", crate::java_error(env)))?;
    let inherited = env
        .call_static_method(
            PROBE,
            "measureInherited",
            "([JI)[D",
            &[JValue::Object(&ids), JValue::Int(iterations)],
        )
        .map_err(|_| crate::java_error(env))?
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
        .map_err(|_| crate::java_error(env))?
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

#[cfg(test)]
mod tests {
    use super::super::retrying;
    use super::*;
    /// Route 13 of the fixture table: `Component.literal`, a game model.
    const COMPONENT: i32 = 13;
    /// Route 15 of the fixture table: an attachment builder's `copyHandler`.
    const COPY_HANDLER: i32 = 15;
    use horizon_native_java::{optional_present, optional_wrap};
    use jni::objects::{JObject, JObjectArray, JString};
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::sync::Arc;
    use std::sync::Barrier;
    use std::thread;
    use std::time::{Duration, Instant};

    extern "system" fn panic_in_jni(mut env: JNIEnv, _class: jni::objects::JClass) {
        super::super::crossing(&mut env, (), || panic!("bridge JNI fixture"));
    }

    extern "C" fn panic_in_ffi() -> i64 {
        ffi_crossing(|| panic!("bridge FFM fixture"))
    }

    /// `decaf.rt.Placeholders.isPlaceholder`: either kind of placeholder (H2).
    fn is_placeholder(env: &mut JNIEnv, object: &JObject) -> bool {
        env.call_static_method(
            "decaf/rt/Placeholders",
            "isPlaceholder",
            "(Ljava/lang/Object;)Z",
            &[JValue::Object(object)],
        )
        .unwrap()
        .z()
        .unwrap()
    }

    fn value_objects(env: &mut JNIEnv) {
        let same = |env: &JNIEnv, a: &JObject, b: &JObject| {
            assert!(env.is_same_object(a, b).unwrap());
        };
        let call = |env: &mut JNIEnv, method, signature, args: &[JValue]| {
            if env
                .call_static_method(PROBE, method, signature, args)
                .is_err()
            {
                panic!("{}", crate::java_error(env));
            }
        };
        // Encoding may have to let a class initializer run, so it borrows per call.
        fn encode<'l>(env: &mut JNIEnv<'l>, value: Value, ty: &str) -> Result<JObject<'l>, Fail> {
            retrying(env, |s, env| s.encode_value(env, value.clone(), ty))
        }
        let unproven = Value::Host(HostRef::new(HostKind::GameValue, "block-pos/7,2,3"));
        assert!(matches!(
            encode(env, unproven, "Ljava/lang/Object;"),
            Err(Fail::Refuse(message)) if message.contains("unresolved host identity")
        ));
        // #705 on HotSpot (docs/hotspot/bridge.md, "Placeholders"): a counted call's
        // placeholder crosses as a Java object of its declared type that refuses every use,
        // and decodes back to the same placeholder. Crossing counts nothing more.
        let counted = with(|s| s.backend.host().unknown_host_call_count());
        let refusals = with(|s| s.refusals.len());
        let key = r#"["example/Source","spec","()Ljava/lang/Object;"]"#;
        let placeholder = Value::Host(HostRef::new(HostKind::UnknownValue, key));
        // A refusal names the producer as the interpreter's `UnknownValueUsed` does.
        let producer = "example/Source#spec()Ljava/lang/Object;";
        for ty in [
            "Ljava/lang/Object;",
            "Ljava/util/List;",
            "Ljava/util/function/Supplier;",
            "Lnet/minecraft/network/chat/Component;",
        ] {
            let object = encode(env, placeholder.clone(), ty)
                .unwrap_or_else(|_| panic!("{ty} has a placeholder"));
            let class = &ty[1..ty.len() - 1];
            assert!(env.is_instance_of(&object, class).unwrap(), "{ty}");
            assert!(env.is_instance_of(&object, "decaf/rt/Placeholder").unwrap());
            let decoded = with(|s| s.decode_value(env, &object, ty).ok().unwrap());
            assert_eq!(decoded, placeholder, "{ty}");
            // Its `toString` is a use: refused, naming the producer, logged nowhere new.
            assert!(
                env.call_method(&object, "toString", "()Ljava/lang/String;", &[])
                    .is_err()
            );
            let thrown = env.exception_occurred().unwrap();
            env.exception_clear().unwrap();
            assert!(env.is_instance_of(&thrown, "decaf/rt/Refused").unwrap());
            let message = env
                .call_method(&thrown, "getMessage", "()Ljava/lang/String;", &[])
                .unwrap()
                .l()
                .unwrap();
            let message: String = env.get_string(&JString::from(message)).unwrap().into();
            assert_eq!(
                message,
                format!(
                    "java/lang/Object#toString()Ljava/lang/String;: unknown value from counted host call {producer} was used"
                ),
                "{ty}"
            );
        }
        // A concrete shim class that is not final: a generated subclass, whose own
        // methods (a stub's `getX` here) refuse in Java before any route runs.
        let vec = encode(env, placeholder.clone(), "Lnet/minecraft/core/Vec3i;")
            .ok()
            .unwrap();
        assert!(
            env.is_instance_of(&vec, "net/minecraft/core/Vec3i")
                .unwrap()
        );
        assert!(env.is_instance_of(&vec, "decaf/rt/Placeholder").unwrap());
        let routed = with(|s| s.backend.host_calls);
        assert!(env.call_method(&vec, "getX", "()I", &[]).is_err());
        let thrown = env.exception_occurred().unwrap();
        env.exception_clear().unwrap();
        let message = env
            .call_method(&thrown, "getMessage", "()Ljava/lang/String;", &[])
            .unwrap()
            .l()
            .unwrap();
        let message: String = env.get_string(&JString::from(message)).unwrap().into();
        assert_eq!(
            message,
            format!(
                "net/minecraft/core/Vec3i#getX()I: unknown value from counted host call {producer} was used"
            )
        );
        assert_eq!(with(|s| s.backend.host_calls), routed);
        // A final concrete shim class: the class itself, allocated without its
        // constructor and bound to the placeholder, so every native refuses it. It cannot
        // implement `Placeholder`, so it is marked: `Placeholders.isPlaceholder` answers
        // for it, and the load-time guard refuses its use naming the producer. (Before
        // the H2 review it was unmarked and the guard let it through.)
        let component = encode(
            env,
            placeholder.clone(),
            "Lnet/minecraft/network/chat/MutableComponent;",
        )
        .ok()
        .unwrap();
        assert!(
            env.is_instance_of(&component, "net/minecraft/network/chat/MutableComponent")
                .unwrap()
        );
        assert!(
            !env.is_instance_of(&component, "decaf/rt/Placeholder")
                .unwrap()
        );
        assert!(is_placeholder(env, &component));
        let (before_refusals, before_raised) = with(|s| (s.refusals.len(), s.raised.len()));
        let site = env.new_string("ifnonnull").unwrap();
        assert!(
            env.call_static_method(
                "decaf/rt/Placeholders",
                "checked",
                "(Ljava/lang/Object;Ljava/lang/String;)Ljava/lang/Object;",
                &[JValue::Object(&component), JValue::Object(&site)],
            )
            .is_err()
        );
        let thrown = env.exception_occurred().unwrap();
        env.exception_clear().unwrap();
        assert!(env.is_instance_of(&thrown, "decaf/rt/Refused").unwrap());
        let message = env
            .call_method(&thrown, "getMessage", "()Ljava/lang/String;", &[])
            .unwrap()
            .l()
            .unwrap();
        let message: String = env.get_string(&JString::from(message)).unwrap().into();
        let used = format!("ifnonnull: unknown value from counted host call {producer} was used");
        assert_eq!(message, used);
        // Already counted at its producer: raised where stage guards look, not counted.
        assert_eq!(with(|s| s.refusals.len()), before_refusals);
        assert_eq!(with(|s| s.raised[before_raised..].to_vec()), [used]);
        let decoded = with(|s| {
            s.decode_value(env, &component, "Ljava/lang/Object;")
                .ok()
                .unwrap()
        });
        assert_eq!(decoded, placeholder);
        // The same live placeholder answers again for a type it already has.
        let first = encode(env, placeholder.clone(), "Ljava/util/List;")
            .ok()
            .unwrap();
        let again = encode(env, placeholder.clone(), "Ljava/util/List;")
            .ok()
            .unwrap();
        same(env, &first, &again);
        // `String`, a box, a final or concrete JDK class, an array and a primitive have no
        // placeholder: refused at return, naming the producer.
        for ty in [
            "Ljava/lang/String;",
            "Ljava/lang/Integer;",
            "Ljava/util/ArrayList;",
            "Ljava/util/AbstractList;",
            "[Ljava/lang/Object;",
            "I",
        ] {
            assert!(
                matches!(
                    encode(env, placeholder.clone(), ty),
                    Err(Fail::Placeholder(key)) if key == producer
                ),
                "{ty}"
            );
        }
        // An `Optional` holding one is a present `Optional` of a placeholder.
        let optional = encode(
            env,
            optional_wrap(placeholder.clone()),
            "Ljava/util/Optional;",
        )
        .ok()
        .unwrap();
        let held = env
            .call_method(&optional, "get", "()Ljava/lang/Object;", &[])
            .unwrap()
            .l()
            .unwrap();
        assert!(env.is_instance_of(&held, "decaf/rt/Placeholder").unwrap());
        assert_eq!(
            with(|s| s.backend.host().unknown_host_call_count()),
            counted
        );
        assert_eq!(with(|s| s.refusals.len()), refusals);
        let id = Value::Host(HostRef::new(HostKind::Identifier, "decaf:held"));
        let optional = optional_wrap(id.clone());
        let optional_class = "Ljava/util/Optional;";
        let obj = encode(env, optional.clone(), optional_class).ok().unwrap();
        let alias = encode(env, optional.clone(), optional_class).ok().unwrap();
        same(env, &obj, &alias);
        let payload = env
            .call_method(&obj, "get", "()Ljava/lang/Object;", &[])
            .unwrap()
            .l()
            .unwrap();
        let decoded = with(|state| {
            state
                .decode_value(env, &payload, "Ljava/lang/Object;")
                .ok()
                .unwrap()
        });
        assert!(
            matches!((&id, decoded), (Value::Host(original), Value::Host(received)) if original.same_object(&received) == Some(true))
        );
        let from_java = env
            .call_static_method(
                "java/util/Optional",
                "of",
                "(Ljava/lang/Object;)Ljava/util/Optional;",
                &[JValue::Object(&payload)],
            )
            .unwrap()
            .l()
            .unwrap();
        let decoded = with(|state| {
            state
                .decode_value(env, &from_java, optional_class)
                .ok()
                .unwrap()
        });
        assert_eq!(optional_present(&decoded), Some(id));
        let back = encode(env, decoded, optional_class).ok().unwrap();
        same(env, &from_java, &back);
        assert!(!env.is_same_object(&obj, &back).unwrap());

        // Real loader fields keep the Java object alive even when a mod holds
        // only weak references. Check the actual pin on first crossing, without
        // depending on the VM honoring System.gc().
        for owner in [
            "net/fabricmc/loader/api/FabricLoader",
            "net/fabricmc/loader/FabricLoader",
            "net/fabricmc/loader/impl/FabricLoaderImpl",
        ] {
            for (name, text, pin) in [
                ("getGameDir", "/horizon/game", true),
                ("getConfigDir", "/horizon/game/config", true),
                ("getGameDirectory", "/horizon/game", false),
                ("getConfigDirectory", "/horizon/game/config", false),
            ] {
                let descriptor = if pin {
                    "()Ljava/nio/file/Path;"
                } else {
                    "()Ljava/io/File;"
                };
                let routes = super::super::Routes::from_table([route(
                    owner,
                    name,
                    descriptor,
                    RouteKind::Virtual,
                )])
                .unwrap();
                let field = routes.get(0).unwrap();
                let answer = Value::Host(HostRef::new(HostKind::Path, text));
                let object = super::super::native_object(
                    env,
                    |_| "directory".into(),
                    |state, _| {
                        Ok(super::super::produced(
                            state,
                            field,
                            0,
                            None,
                            answer.clone(),
                        ))
                    },
                );
                assert!(!object.is_null(), "{owner}.{name}");
                let pinned = with(|s| s.session_pins.contains_key(&s.handles.id(&answer).unwrap()));
                assert_eq!(pinned, pin, "{owner}.{name}");
            }
        }

        let path = Value::Host(HostRef::new(HostKind::Path, "/horizon/game"));
        let path_obj = encode(env, path.clone(), "Ljava/nio/file/Path;")
            .ok()
            .unwrap();
        let alias = encode(env, path.clone(), "Ljava/lang/Object;")
            .ok()
            .unwrap();
        same(env, &path_obj, &alias);
        assert!(
            !with(|s| s.session_pins.contains_key(&s.handles.id(&path).unwrap())),
            "equal text alone must never pin a Path"
        );
        let decoded = with(|state| {
            state
                .decode_value(env, &path_obj, "Ljava/nio/file/Path;")
                .ok()
                .unwrap()
        });
        assert!(
            matches!((path, decoded), (Value::Host(original), Value::Host(received)) if original.same_object(&received) == Some(true))
        );

        // A game model through the session: the component it allocates crosses
        // back as its shim.
        let component =
            with(|state| state.model_call(COMPONENT, &[Value::Ref(Some("probe".into()))])).unwrap();
        let value = encode(
            env,
            component.clone(),
            "Lnet/minecraft/network/chat/Component;",
        )
        .ok()
        .unwrap();
        assert!(
            env.is_instance_of(&value, "net/minecraft/network/chat/MutableComponent")
                .unwrap()
        );
        // A real object of a marked final shim class is no placeholder.
        assert!(!is_placeholder(env, &value));
        let alias = encode(env, component, "Ljava/lang/Object;").ok().unwrap();
        same(env, &value, &alias);

        // A shim class initializer that calls a native runs while the state is free.
        // `EnvType` has not been initialized in this JVM yet, so reading its constant
        // gives the state back first. The initializer reads an unmodelled static field:
        // counted, and its answer is that read's placeholder (#705).
        let server = with(|state| {
            state
                .enum_constant("net/fabricmc/api/EnvType", "SERVER")
                .ok()
                .unwrap()
        });
        let value = encode(env, server, "Ljava/lang/Object;").ok().unwrap();
        let actual = env
            .get_static_field(
                "net/fabricmc/api/EnvType",
                "SERVER",
                "Lnet/fabricmc/api/EnvType;",
            )
            .unwrap()
            .l()
            .unwrap();
        same(env, &actual, &value);
        call(env, "checkInitializerAdmitted", "()V", &[]);
        with(|s| assert_eq!(s.backend.host().unknown_host_call_count(), 3));
        assert_eq!(super::super::reentrant_refusals(), 0);
    }

    fn bridge_fixture(test: &str) -> Option<(crate::vm::Vm, PathBuf)> {
        bridge_fixture_with_shims(test, None)
    }

    fn bridge_fixture_with_shims(
        test: &str,
        shims: Option<&Path>,
    ) -> Option<(crate::vm::Vm, PathBuf)> {
        // A process holds one HotSpot VM, and since H10 this test shares its binary with
        // `vm.rs`'s lifecycle tests. It runs in a child process of its own, as H6's does.
        if std::env::var_os("DECAF_BRIDGE_TEST_CHILD").is_none() {
            let output = Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    &format!("bridge::bench::tests::{test}"),
                    "--include-ignored",
                    "--nocapture",
                ])
                .env("DECAF_BRIDGE_TEST_CHILD", "1")
                // Its lambda-GC probe's facts file is the spike's headerless format (realpack-r13).
                .env("DECAF_SPIKE_FACTS", "1")
                .output()
                .unwrap();
            let stdout = String::from_utf8_lossy(&output.stdout);
            assert!(
                output.status.success() && stdout.contains("1 passed"),
                "{stdout}\n{}",
                String::from_utf8_lossy(&output.stderr)
            );
            return None;
        }
        let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
        // A failed probe or a recycled guest PID can leave another probe's
        // classes in scratch. In particular the ordinary Component stub has
        // no literal(String) and must never shadow the pinned fixture.
        let scratch = crate_dir.join("../../scratch");
        std::fs::create_dir_all(&scratch).unwrap();
        let output = tempfile::Builder::new()
            .prefix("bridge-test-")
            .tempdir_in(scratch)
            .unwrap();
        let out = output.path().to_owned();
        let mut javac = Command::new("javac");
        javac.arg("--release").arg("25").arg("-d").arg(&out);
        // Fixture stubs sit in their API's package, such as `net/minecraft/core`. H7's
        // `decaf.rt.mixin.impl` compiles only against the Mixin jars, which this test does
        // not load, so it is left out as `tests/neoforge/build.sh` leaves it out.
        fn java_sources(dir: &Path, out: &mut Vec<PathBuf>) {
            for source in std::fs::read_dir(dir).unwrap() {
                let path = source.unwrap().path();
                if path.is_dir() {
                    // decaf.rt.logging.impl needs the logging jars, which no parent here serves.
                    if path.ends_with("mixin/impl") || path.ends_with("logging/impl") {
                        continue;
                    }
                    java_sources(&path, out);
                } else if path.extension().is_some_and(|ext| ext == "java") {
                    out.push(path);
                }
            }
        }
        let mut sources = Vec::new();
        java_sources(&crate_dir.join("java/decaf/rt"), &mut sources);
        // These probes need the pinned Identifier and chat classes.
        // Keep the ordinary bridge stubs out of their class paths.
        match test {
            "transfer_sessions" => {
                sources.push(crate_dir.join("tests/oracle/TransferSessions.java"))
            }
            "chat_value_identity" => {
                sources.push(crate_dir.join("tests/fixtures/chat/ChatValues.java"))
            }
            "click_to_copy_text" => {
                sources.push(crate_dir.join("tests/fixtures/chat/ClickToCopy.java"))
            }
            "break_listeners_share_one_position"
            | "vanilla_entity_type_identity"
            | "vanilla_entity_type_selection_at_set_construction"
            | "registry_keys_answer_only_a_registered_id"
            | "block_registry_views_hold_every_block"
            | "fabrics_simple_particles_are_objects_of_its_class"
            | "the_empty_stack_field_is_one_object"
            | "the_dispenser_map_answers_only_the_vanilla_brush"
            | "identifier_registration_dispatches_once"
            | "resource_key_sessions"
            | "verified_custom_property_factory_graph"
            | "w1220_item_value_records"
            | "cooking_fuel_records"
            | "w1220_entity_data_accessor_identity"
            | "equipment_damage_literals"
            | "attribute_modifier_numbers"
            | "review_w1220_p4_define_id_on_an_interface_is_not_answered" => {}
            _ => java_sources(&crate_dir.join("src/bridge/fixtures"), &mut sources),
        }
        for path in &sources {
            javac.arg(path);
        }
        if matches!(
            test,
            "typed_registration"
                | "transfer_sessions"
                | "verified_block_graph_matches_live_shim_reads"
                | "verified_custom_property_factory_graph"
                | "chat_value_identity"
                | "click_to_copy_text"
                | "w1220_entity_data_accessor_identity"
                | "review_w1220_p4_define_id_on_an_interface_is_not_answered"
                | "voxel_shape_for_all_boxes"
                | "registry_keys_answer_only_a_registered_id"
                | "block_registry_views_hold_every_block"
                | "fabrics_simple_particles_are_objects_of_its_class"
                | "the_empty_stack_field_is_one_object"
                | "equipment_damage_literals"
                | "attribute_modifier_numbers"
        ) {
            let cp = std::env::join_paths(std::iter::once(shims.unwrap().join("shims.jar")).chain(
                std::env::split_paths(&std::env::var_os("DECAF_SCAN_LIBS_CP").unwrap()),
            ))
            .unwrap();
            javac.arg("-cp").arg(cp);
            if test == "typed_registration" {
                javac.arg(crate_dir.join("tests/fixtures/registration/TypedRegistration.java"));
            } else if test == "verified_custom_property_factory_graph" {
                javac.arg(crate_dir.join("tests/fixtures/blockstate/FactoryBlock.java"));
                javac.arg(crate_dir.join("tests/fixtures/blockstate/PoiStatesProbe.java"));
                javac.arg(crate_dir.join("tests/fixtures/blockstate/PutReceiversProbe.java"));
                javac.arg(crate_dir.join("tests/fixtures/blockstate/IntegerBoundsProbe.java"));
                javac.arg(crate_dir.join("tests/fixtures/blockstate/BlockNumbersProbe.java"));
                javac.arg(crate_dir.join("tests/fixtures/items/ToolNumbersProbe.java"));
                javac.arg(crate_dir.join("tests/fixtures/shapes/ShapeTurnsProbe.java"));
                javac.arg(crate_dir.join("tests/fixtures/shapes/cobblefurnies/ShapeUtil.java"));
                javac.arg(
                    crate_dir
                        .join("tests/fixtures/shapes/cobblefurnies/ConnectedCounterShapes.java"),
                );
                javac.arg(crate_dir.join("tests/fixtures/items/StateLiteralsProbe.java"));
            } else if test == "verified_block_graph_matches_live_shim_reads" {
                javac.arg(crate_dir.join("tests/fixtures/blockstate/VerifiedBlock.java"));
            } else if test == "w1220_entity_data_accessor_identity"
                || test == "review_w1220_p4_define_id_on_an_interface_is_not_answered"
            {
                javac.arg(crate_dir.join("tests/fixtures/entitydata/EntityDataProbe.java"));
            } else if test == "registry_keys_answer_only_a_registered_id" {
                javac.arg(crate_dir.join("tests/fixtures/registration/RegistryKeysProbe.java"));
            } else if test == "block_registry_views_hold_every_block" {
                javac.arg(crate_dir.join("tests/fixtures/registration/RegistryViewsProbe.java"));
            } else if test == "the_empty_stack_field_is_one_object" {
                javac.arg(crate_dir.join("tests/fixtures/registration/EmptyStackProbe.java"));
            } else if test == "fabrics_simple_particles_are_objects_of_its_class" {
                javac.arg(crate_dir.join("tests/fixtures/registration/FabricParticleProbe.java"));
            } else if test == "equipment_damage_literals" {
                javac.arg(crate_dir.join("tests/fixtures/items/EquipmentLiteralsProbe.java"));
            } else if test == "attribute_modifier_numbers" {
                javac.arg(crate_dir.join("tests/fixtures/items/AttributeNumbersProbe.java"));
                javac.arg(crate_dir.join("tests/fixtures/items/AttributeTestLoader.java"));
                javac.arg(crate_dir.join("tests/fixtures/items/SkilletShapes.java"));
            } else if test == "voxel_shape_for_all_boxes" {
                javac.arg(crate_dir.join("tests/fixtures/shapes/BoxCollector.java"));
            }
        }
        assert!(javac.status().unwrap().success());
        if matches!(test, "chat_value_identity" | "click_to_copy_text") {
            assert!(
                !out.join("net/minecraft/network/chat").exists(),
                "compiled chat stubs"
            );
        }
        use decaf_hotspot::vm::{Vm, VmConfig};
        let mut cp = vec![out.clone()];
        if test == "transfer_sessions" {
            // The real Fabric lookup classes use LoggerFactory. Keep the complete
            // runtime logging stack and binding, replacing only the build's
            // shim jar by the audited release, as in tests/fabric_api_audit.rs.
            let runtime = std::env::var_os("DECAF_FABRIC_CP").expect("set DECAF_FABRIC_CP");
            let release = shims.unwrap().join("shims.jar");
            for entry in std::env::split_paths(&runtime) {
                if entry.ends_with("shims-fabric.jar") {
                    cp.push(release.clone());
                } else if !entry.as_os_str().is_empty() {
                    cp.push(entry);
                }
            }
            assert!(
                cp.contains(&release),
                "DECAF_FABRIC_CP lacks shims-fabric.jar"
            );
        } else if let Some(dir) = shims {
            cp.push(dir.join("shims.jar"));
            let libs = std::env::var_os("DECAF_SCAN_LIBS_CP").unwrap();
            // These isolated loader tests compile no logging/impl (see
            // java_sources). Give them only their API dependencies. A partial
            // logging stack is correctly rejected by GameLogging.ensure.
            cp.extend(std::env::split_paths(&libs).filter(|path| {
                !matches!(
                    test,
                    "game_rule_literal_sites" | "attribute_modifier_numbers"
                ) || path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| {
                        ["brigadier-", "datafixerupper-", "fastutil-", "guava-"]
                            .iter()
                            .any(|prefix| name.starts_with(prefix))
                    })
            }));
        }
        if test == "voxel_shape_for_all_boxes" {
            // The real `VoxelShape` declares a lambda over commons-lang3's `MutableObject`
            // (`closestPointTo`); carrier generation reflects over its declared methods, so the
            // jar must load, as it does in the game's library set. It sits beside the pinned
            // libraries in the same directory.
            let libs = std::env::var_os("DECAF_SCAN_LIBS_CP").unwrap();
            let dir = std::env::split_paths(&libs)
                .next()
                .and_then(|path| path.parent().map(Path::to_owned))
                .unwrap();
            let lang3 = std::fs::read_dir(&dir)
                .unwrap()
                .map(|entry| entry.unwrap().path())
                .find(|path| {
                    path.file_name()
                        .and_then(|name| name.to_str())
                        .is_some_and(|name| {
                            name.starts_with("commons-lang3-") && name.ends_with(".jar")
                        })
                })
                .unwrap_or_else(|| {
                    panic!("no commons-lang3 jar beside the pinned libraries in {dir:?}")
                });
            cp.push(lang3);
        }
        let cp = std::env::join_paths(cp).unwrap();
        let mut config = VmConfig::from_env(cp.to_str().unwrap()).unwrap();
        config
            .options
            .push("--enable-native-access=ALL-UNNAMED".into());
        Some((Vm::create(&config).unwrap(), output.keep()))
    }

    // Only the pinned Fabric facts admit these statics and the registration record. Other
    // releases still go through the generic scan and all existing checks.
    fn audited_object_classes(facts: &Facts) -> Vec<&'static str> {
        super::super::EXACT_SHIM_OBJECT_OVERRIDDEN
            .iter()
            .map(|entry| entry.class)
            .filter(|&class| {
                !matches!(
                    class,
                    super::super::PROVIDER_CHECK
                        | super::super::LEVEL_RESOURCE
                        | super::super::INTERACTION_SUCCESS
                        | super::super::INTERACTION_FAIL
                        | super::super::INTERACTION_PASS
                        | super::super::INTERACTION_TRY_EMPTY_HAND
                        | super::super::TOOL_MATERIAL
                        | super::super::poi_types::OWNER
                        | super::super::ENUM_PROPERTY
                        | super::super::BOOLEAN_PROPERTY
                        | super::super::INTEGER_PROPERTY
                        | super::super::COLOR_COLLECTION
                        | super::super::FILE_TO_ID
                        | horizon_native_java::hotspot_api::blocks::STATE
                        | super::super::STYLE
                        | super::super::TEXT_COLOR
                ) || facts.pinned_fabric_surface()
            })
            .collect()
    }

    const BLOCK_STATES: &str = "Lcom/google/common/collect/ImmutableList;";

    /// The `link_fault` points of one lazy link, in order: before the owner is set,
    /// before the list is copied, and before the copy is stored.
    const LINK_STEPS: usize = 3;

    /// `object.name`, a reference field.
    fn reference_field<'l>(
        env: &mut JNIEnv<'l>,
        object: &JObject,
        name: &str,
        ty: &str,
    ) -> Result<JObject<'l>, String> {
        env.get_field(object, name, ty)
            .and_then(|v| v.l())
            .map_err(|_| crate::java_error(env))
    }

    /// Encode `value` with the link's throwing point `step` armed. It must fail with
    /// the Java exception pending and keep no handle, although the abandoned object
    /// is still live: its local reference stays in this frame.
    fn fail_link(env: &mut JNIEnv, value: &Value, ty: &str, step: usize) {
        use super::super::block_states::LINK_FAULT;
        LINK_FAULT.set(Some(step));
        with(|state| {
            let failed = state.encode_value(env, value.clone(), ty);
            assert!(matches!(failed, Err(Fail::Jni)), "step {step}: {failed:?}");
            assert_eq!(LINK_FAULT.take(), None, "step {step} did not throw");
            assert!(env.exception_check().unwrap(), "step {step}");
            env.exception_clear().unwrap();
            assert_eq!(state.handles.id(value), None, "step {step}");
        });
    }

    /// A state whose link throws is not the answer of the next read. That read makes a
    /// new object with its owner set, held by the definition's chain.
    fn failed_lazy_links_leave_no_handle(env: &mut JNIEnv, block: &JObject) -> Result<(), String> {
        use horizon_native_java::Boxed;
        use horizon_native_java::hotspot_api::blocks::{DEFINITION, STATE};
        let package = "net/minecraft/world/level/block/state";
        let state_desc = format!("L{STATE};");
        let property_desc = format!("L{};", super::super::BOOLEAN_PROPERTY);
        let def = reference_field(env, block, "stateDefinition", &format!("L{DEFINITION};"))?;
        for step in 0..LINK_STEPS {
            let property = env
                .get_static_field(
                    "fixture/blocks/FactoryBlock$Large",
                    format!("B{step}"),
                    &property_desc,
                )
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            // `any()` with one flag cleared: a state nothing has named yet.
            let value = with(|state| {
                let definition = state
                    .decode_value(env, &def, &format!("L{DEFINITION};"))
                    .unwrap();
                let property = state.decode_value(env, &property, &property_desc).unwrap();
                let host = state.backend.host();
                let any = route(
                    DEFINITION,
                    "any",
                    &format!("()L{package}/StateHolder;"),
                    RouteKind::Virtual,
                );
                let first = host
                    .jvm_block_call(&any.member, &definition, &[])
                    .unwrap()
                    .expect("first state");
                let set = route(
                    STATE,
                    "setValue",
                    &format!(
                        "(L{package}/properties/Property;Ljava/lang/Comparable;)Ljava/lang/Object;"
                    ),
                    RouteKind::Virtual,
                );
                let cleared = Value::Boxed(Boxed::Boolean(false));
                let value = host
                    .jvm_block_call(&set.member, &first, &[property, cleared])
                    .unwrap()
                    .expect("changed state");
                assert_eq!(state.handles.id(&value), None, "state already named");
                value
            });
            let before = reference_field(env, &def, "states", BLOCK_STATES)?;
            fail_link(env, &value, &state_desc, step);
            let after = reference_field(env, &def, "states", BLOCK_STATES)?;
            assert!(env.is_same_object(&before, &after).unwrap(), "step {step}");

            let made = with(|state| state.encode_value(env, value.clone(), &state_desc).unwrap());
            let owner = reference_field(env, &made, "owner", "Ljava/lang/Object;")?;
            assert!(env.is_same_object(&owner, block).unwrap(), "step {step}");
            let cell = reference_field(env, &def, "states", BLOCK_STATES)?;
            for (index, want) in [(0, &made), (1, &before)] {
                let item = env
                    .call_method(&cell, "get", "(I)Ljava/lang/Object;", &[JValue::Int(index)])
                    .and_then(|v| v.l())
                    .map_err(|_| crate::java_error(env))?;
                assert!(env.is_same_object(&item, want).unwrap(), "step {step}");
            }
            let again = with(|state| state.encode_value(env, value, &state_desc).unwrap());
            assert!(env.is_same_object(&again, &made).unwrap(), "step {step}");
        }
        Ok(())
    }

    /// The same for the definition, which the block's own field holds.
    fn failed_lazy_definitions_leave_no_handle(
        env: &mut JNIEnv,
        block: &JObject,
    ) -> Result<(), String> {
        use horizon_native_java::hotspot_api::blocks::DEFINITION;
        let desc = format!("L{DEFINITION};");
        let bound = reference_field(env, block, "stateDefinition", &desc)?;
        let value = with(|state| state.decode_value(env, &bound, &desc).unwrap());
        for step in 0..LINK_STEPS {
            // Back to a block whose definition nothing has read.
            with(|state| state.forget_unlinked(&value));
            env.set_field(
                block,
                "stateDefinition",
                &desc,
                JValue::Object(&JObject::null()),
            )
            .map_err(|_| crate::java_error(env))?;
            fail_link(env, &value, &desc, step);
            let unbound = reference_field(env, block, "stateDefinition", &desc)?;
            assert!(unbound.is_null(), "step {step}");

            let made = with(|state| state.encode_value(env, value.clone(), &desc).unwrap());
            let bound = reference_field(env, block, "stateDefinition", &desc)?;
            assert!(env.is_same_object(&bound, &made).unwrap(), "step {step}");
            let owner = reference_field(env, &made, "owner", "Ljava/lang/Object;")?;
            assert!(env.is_same_object(&owner, block).unwrap(), "step {step}");
            let states = reference_field(env, &made, "states", BLOCK_STATES)?;
            assert!(!states.is_null(), "step {step}");
            let size = env
                .call_method(&states, "size", "()I", &[])
                .and_then(|v| v.i())
                .map_err(|_| crate::java_error(env))?;
            assert_eq!(size, 0, "step {step}");
        }
        Ok(())
    }

    /// A new block whose eager definition nothing has read, and the values of its
    /// graph: the definition, then every state. None of them has a handle.
    fn unread_eager_block<'l>(
        env: &mut JNIEnv<'l>,
        class: &str,
        builder: &JObject,
    ) -> Result<(JObject<'l>, Vec<Value>), String> {
        use horizon_native_java::hotspot_api::blocks::DEFINITION;
        let props = "net/minecraft/world/level/block/state/BlockBehaviour$Properties";
        let owner = "net/minecraft/world/level/block/Block";
        let block = env
            .new_object(class, format!("(L{props};)V"), &[JValue::Object(builder)])
            .map_err(|_| crate::java_error(env))?;
        let graph = with(|state| {
            let value = state
                .decode_value(env, &block, &format!("L{owner};"))
                .unwrap();
            let get = route(
                owner,
                "getStateDefinition",
                &format!("()L{DEFINITION};"),
                RouteKind::Virtual,
            );
            let host = state.backend.host();
            let read = host
                .jvm_block_call(&get.member, &value, &[])
                .unwrap()
                .expect("verified definition");
            let Value::Host(handle) = &read else {
                panic!("typed definition")
            };
            let (_, definition, states) = host.jvm_block_graph(handle).expect("eager graph");
            assert_eq!(definition, read);
            let mut graph = vec![definition];
            graph.extend(states);
            graph
        });
        assert_unread(env, &block, &graph, "new block")?;
        Ok((block, graph))
    }

    /// The block holds no definition, and no handle names any part of its graph.
    fn assert_unread(
        env: &mut JNIEnv,
        block: &JObject,
        graph: &[Value],
        at: &str,
    ) -> Result<(), String> {
        use horizon_native_java::hotspot_api::blocks::DEFINITION;
        let bound = reference_field(env, block, "stateDefinition", &format!("L{DEFINITION};"))?;
        assert!(bound.is_null(), "{at}: partial graph on the block");
        with(|state| {
            for value in graph {
                assert_eq!(state.handles.id(value), None, "{at}: {value:?}");
            }
            let left = state.handles.ids_where(|value| graph.contains(value));
            assert!(left.is_empty(), "{at}: {left:?}");
        });
        Ok(())
    }

    /// The block holds the complete graph, and each value's handle names the object in it.
    fn assert_linked(
        env: &mut JNIEnv,
        block: &JObject,
        graph: &[Value],
        at: &str,
    ) -> Result<(), String> {
        use horizon_native_java::hotspot_api::blocks::{DEFINITION, STATE};
        let def_desc = format!("L{DEFINITION};");
        let def = reference_field(env, block, "stateDefinition", &def_desc)?;
        assert!(!def.is_null(), "{at}");
        let states = reference_field(env, &def, "states", BLOCK_STATES)?;
        let size = env
            .call_method(&states, "size", "()I", &[])
            .and_then(|v| v.i())
            .map_err(|_| crate::java_error(env))?;
        assert_eq!(size as usize, graph.len() - 1, "{at}");
        for (index, value) in graph.iter().enumerate() {
            let (held, desc) = if index == 0 {
                (env.new_local_ref(&def).unwrap(), def_desc.clone())
            } else {
                let held = env
                    .call_method(
                        &states,
                        "get",
                        "(I)Ljava/lang/Object;",
                        &[JValue::Int(index as i32 - 1)],
                    )
                    .and_then(|v| v.l())
                    .map_err(|_| crate::java_error(env))?;
                (held, format!("L{STATE};"))
            };
            let owner = reference_field(env, &held, "owner", "Ljava/lang/Object;")?;
            assert!(env.is_same_object(&owner, block).unwrap(), "{at}: {index}");
            let read = with(|state| state.encode_value(env, value.clone(), &desc).unwrap());
            assert!(env.is_same_object(&read, &held).unwrap(), "{at}: {index}");
        }
        Ok(())
    }

    /// An eager graph that fails at any step leaves the block unread, and the next read
    /// builds one complete graph.
    fn failed_eager_graphs_leave_no_handle(
        env: &mut JNIEnv,
        class: &str,
        builder: &JObject,
    ) -> Result<(), String> {
        use super::super::block_states::LINK_FAULT;
        use horizon_native_java::hotspot_api::blocks::{DEFINITION, STATE};
        let def_desc = format!("L{DEFINITION};");
        let state_desc = format!("L{STATE};");
        let counts = || {
            with(|state| {
                (
                    state.backend.host_calls,
                    state.backend.host().unknown_host_call_count(),
                )
            })
        };
        for wants_definition in [true, false] {
            let (block, graph) = unread_eager_block(env, class, builder)?;
            let before = counts();
            // Before and after each object is encoded, before the list is copied, and
            // before the copy is stored.
            let steps = 2 * graph.len() + 2;
            let (value, desc) = if wants_definition {
                (&graph[0], &def_desc)
            } else {
                (graph.last().unwrap(), &state_desc)
            };
            for step in 0..steps {
                fail_link(env, value, desc, step);
                assert_unread(env, &block, &graph, &format!("step {step}"))?;
            }
            // A refusal, with no Java exception.
            with(|state| {
                let refused = state.encode_value(env, value.clone(), "Ljava/lang/Runnable;");
                assert!(
                    matches!(&refused, Err(Fail::Refuse(why)) if why.contains("does not implement")),
                    "{refused:?}"
                );
            });
            assert!(!env.exception_check().unwrap());
            assert_unread(env, &block, &graph, "refused type")?;
            // The JVM's own error, thrown after every object was encoded.
            with(|state| {
                let failed = state.encode_value(env, value.clone(), "Lfixture/blocks/Missing;");
                assert!(matches!(failed, Err(Fail::Jni)), "{failed:?}");
            });
            assert!(env.exception_check().unwrap());
            env.exception_clear().unwrap();
            assert_unread(env, &block, &graph, "missing type")?;

            // Armed one past the last step: every step runs, and none throws.
            LINK_FAULT.set(Some(steps));
            let made = with(|state| state.encode_value(env, value.clone(), desc).unwrap());
            assert_eq!(LINK_FAULT.take(), Some(0), "steps of one graph");
            assert_linked(env, &block, &graph, "retry")?;
            assert_eq!(counts(), before);
            if wants_definition {
                live_handles_survive_a_failed_graph(env, &block, &graph, &made, steps)?;
            }
        }
        // Through the shim: the mod sees the error itself, and its next read succeeds.
        let (block, graph) = unread_eager_block(env, class, builder)?;
        let unknown = counts().1;
        let block_class = "net/minecraft/world/level/block/Block";
        let getter = format!("(L{block_class};)L{DEFINITION};");
        LINK_FAULT.set(Some(graph.len()));
        let thrown = env.call_static_method(
            block_class,
            "$decaf$get$stateDefinition",
            &getter,
            &[JValue::Object(&block)],
        );
        assert!(thrown.is_err());
        assert_eq!(LINK_FAULT.take(), None);
        let error = env.exception_occurred().unwrap();
        env.exception_clear().unwrap();
        assert!(
            env.is_instance_of(&error, "java/lang/OutOfMemoryError")
                .unwrap()
        );
        assert_unread(env, &block, &graph, "shim read")?;
        env.call_static_method(
            block_class,
            "$decaf$get$stateDefinition",
            &getter,
            &[JValue::Object(&block)],
        )
        .map_err(|_| crate::java_error(env))?;
        assert_linked(env, &block, &graph, "shim retry")?;
        assert_eq!(counts().1, unknown);
        Ok(())
    }

    /// Only the handles of the failed attempt go. `definition` keeps the states alive.
    fn live_handles_survive_a_failed_graph(
        env: &mut JNIEnv,
        block: &JObject,
        graph: &[Value],
        definition: &JObject,
        steps: usize,
    ) -> Result<(), String> {
        use horizon_native_java::hotspot_api::blocks::{DEFINITION, STATE};
        let desc = format!("L{DEFINITION};");
        let ids = |from: usize| {
            with(|state| {
                graph[from..]
                    .iter()
                    .map(|value| state.handles.id(value).expect("live handle"))
                    .collect::<Vec<_>>()
            })
        };
        let states = ids(1);
        // Not a state a game reaches: the definition alone has to be made again.
        with(|state| state.forget_unlinked(&graph[0]));
        env.set_field(
            block,
            "stateDefinition",
            &desc,
            JValue::Object(&JObject::null()),
        )
        .map_err(|_| crate::java_error(env))?;
        fail_link(env, &graph[0], &desc, steps - 1);
        assert_eq!(ids(1), states);
        let again = with(|state| state.encode_value(env, graph[0].clone(), &desc).unwrap());
        assert!(!env.is_same_object(&again, definition).unwrap());
        assert_eq!(ids(1), states);
        assert_linked(env, block, graph, "definition made again")?;
        // The "already bound" refusal leaves the bound graph's handles alone.
        with(|state| state.forget_unlinked(&graph[1]));
        let others = ids(2);
        with(|state| {
            let refused = state.encode_value(env, graph[1].clone(), &format!("L{STATE};"));
            assert!(
                matches!(&refused, Err(Fail::Refuse(why)) if why.contains("already bound")),
                "{refused:?}"
            );
            assert!(state.handles.id(&graph[0]).is_some());
        });
        assert_eq!(ids(2), others);
        Ok(())
    }

    /// No JVM: a given-up handle answers no lookup, and Java's late release of the
    /// dead object leaves the handle that replaced it.
    #[test]
    fn a_given_up_block_state_handle_is_not_found_again() {
        let mut state = State::new(StdHost::with_counted_history(), Facts::default());
        let value = Value::Host(HostRef::new(
            HostKind::JvmBlockState,
            "blockstate/demo/Block#01[lit=true]",
        ));
        let (first, second) = ((1 << 32) | 1, (1 << 32) | 2);
        state.remember(first, value.clone(), false);
        assert_eq!(state.handles.id(&value), Some(first));
        state.forget_unlinked(&value);
        assert_eq!(state.handles.id(&value), None);
        assert!(state.handles.get(first).is_none());
        // Nothing left to give up.
        state.forget_unlinked(&value);
        state.remember(second, value.clone(), false);
        assert!(state.handles.remove(first).is_none());
        assert_eq!(state.handles.id(&value), Some(second));
        assert_eq!(state.unknown_count(), 0);
    }

    /// `PoiTypes.registerBlockStates` on states of `block`, by the native a static invoker's proxy
    /// calls: 26.3 puts, then throws on a previous holder.
    fn poi_state_writes<'l>(env: &mut JNIEnv<'l>, block: &JObject<'l>) -> Result<(), String> {
        const PROBE: &str = "fixture/blocks/PoiStatesProbe";
        const BLOCK: &str = "Lnet/minecraft/world/level/block/Block;";
        const UNDELIVERED: &str = "decaf/PoiTypes#<states not delivered>()V";
        const REGISTER: &str = "net/minecraft/world/entity/ai/village/poi/PoiTypes#registerBlockStates(Lnet/minecraft/core/Holder;Ljava/util/Set;)V";
        let total = || with(|state| state.backend.host().unknown_host_call_count());
        let count = |key: &str| {
            with(|state| {
                state
                    .backend
                    .host()
                    .unknown_host_calls()
                    .into_iter()
                    .find(|(name, _)| name == key)
                    .map_or(0, |(_, count)| count)
            })
        };
        let entries = || with(|state| state.item_values.poi_map.len());
        let exposed = |to: Option<bool>| {
            with(|state| {
                let was = state.backend.poi_map_exposed;
                state.backend.poi_map_exposed = to.unwrap_or(was);
                was
            })
        };
        let holder = |env: &mut JNIEnv<'l>| {
            env.call_static_method(PROBE, "holder", "()Ljava/lang/Object;", &[])
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))
        };
        let set = |env: &mut JNIEnv<'l>, from: i32, to: i32, kind: &str| {
            let kind = env.new_string(kind).unwrap();
            env.call_static_method(
                PROBE,
                "states",
                format!("({BLOCK}IILjava/lang/String;)Ljava/lang/Object;"),
                &[
                    JValue::Object(block),
                    JValue::Int(from),
                    JValue::Int(to),
                    JValue::Object(&kind),
                ],
            )
            .and_then(|v| v.l())
            .map_err(|_| crate::java_error(env))
        };
        let register = |env: &mut JNIEnv<'l>, holder: &JObject, states: &JObject| {
            let site = env.new_string("fixture").unwrap();
            env.call_static_method(
                "decaf/rt/Bridge",
                "registerPoiStates",
                "(Ljava/lang/Object;Ljava/lang/Object;Ljava/lang/String;)V",
                &[
                    JValue::Object(holder),
                    JValue::Object(states),
                    JValue::Object(&site),
                ],
            )
            .map(|_| ())
            .map_err(|_| crate::java_error(env))
        };
        let holds = |env: &mut JNIEnv<'l>, from: i32, to: i32, holder: &JObject| {
            let before = total();
            env.call_static_method(
                PROBE,
                "holds",
                format!("({BLOCK}IILjava/lang/Object;)V"),
                &[
                    JValue::Object(block),
                    JValue::Int(from),
                    JValue::Int(to),
                    JValue::Object(holder),
                ],
            )
            .map_err(|_| crate::java_error(env))?;
            assert_eq!(total(), before, "a hit is not counted");
            Ok::<(), String>(())
        };
        let read_counts = |env: &mut JNIEnv<'l>, at: i32| {
            [false, true].map(|has| {
                let before = total();
                let read = env.call_static_method(
                    PROBE,
                    "read",
                    format!("({BLOCK}IZ)V"),
                    &[
                        JValue::Object(block),
                        JValue::Int(at),
                        JValue::Bool(has.into()),
                    ],
                );
                if read.is_err() {
                    let _ = crate::java_error(env);
                }
                total() - before
            })
        };

        // Two types with disjoint states. A state nobody registered is not known to be absent.
        let (first, second) = (holder(env)?, holder(env)?);
        let states = set(env, 0, 3, "plain")?;
        register(env, &first, &states)?;
        let states = set(env, 3, 5, "plain")?;
        register(env, &second, &states)?;
        assert_eq!((entries(), count(UNDELIVERED), count(REGISTER)), (5, 2, 0));
        holds(env, 0, 3, &first)?;
        holds(env, 3, 5, &second)?;
        assert_eq!(read_counts(env, 5), [1, 1]);
        // An empty set writes nothing, so nothing goes undelivered.
        let states = set(env, 0, 0, "plain")?;
        register(env, &first, &states)?;
        assert_eq!((entries(), count(UNDELIVERED)), (5, 2));

        // A duplicate across types, in the middle of the set. The state before it stays written,
        // its own holder is replaced, and the one after it is never reached.
        let third = holder(env)?;
        let states = set(env, 6, 7, "plain")?;
        for (from, to) in [(4, 5), (7, 8)] {
            let more = set(env, from, to, "plain")?;
            env.call_method(
                &states,
                "addAll",
                "(Ljava/util/Collection;)Z",
                &[JValue::Object(&more)],
            )
            .map_err(|_| crate::java_error(env))?;
        }
        let before = total();
        let thrown = register(env, &third, &states).unwrap_err();
        // The game's text prints the state. While the host counts StateHolder.toString, the call
        // ends in that refusal instead; the writes are the same.
        if total() == before + 1 {
            assert!(
                thrown.contains("IllegalStateException")
                    && thrown.contains(" is defined in more than one PoI type"),
                "{thrown}"
            );
        } else {
            assert!(!thrown.contains("more than one PoI type"), "{thrown}");
        }
        assert_eq!((entries(), count(UNDELIVERED), count(REGISTER)), (6, 3, 0));
        holds(env, 6, 7, &third)?;
        holds(env, 4, 5, &third)?;
        holds(env, 3, 4, &second)?;
        assert_eq!(read_counts(env, 7), [1, 1]);
        // The same type again is a duplicate too.
        let states = set(env, 0, 1, "plain")?;
        assert!(register(env, &first, &states).is_err());
        holds(env, 0, 3, &first)?;
        assert!(!exposed(None));

        // Operands that are not modelled: counted once, nothing written, and nothing read or
        // written after it, for the game would have gone on.
        let unknown = super::super::placeholder_value(&MethodRef {
            owner: "example/Source".into(),
            name: "holder".into(),
            descriptor: "()Lnet/minecraft/core/Holder;".into(),
        });
        let unknown = super::super::retrying(env, |s, env| {
            s.encode_value(env, unknown.clone(), "Lnet/minecraft/core/Holder;")
        })
        .map_err(|fail| format!("{fail:?}"))?;
        let plain = set(env, 8, 9, "plain")?;
        let null = set(env, 8, 9, "null")?;
        let subclass = set(env, 8, 9, "subclass")?;
        let none = JObject::null();
        for (what, holder, states) in [
            ("null holder", &none, &plain),
            ("counted holder", &unknown, &plain),
            ("not a holder", &plain, &plain),
            ("null set", &first, &none),
            ("null state", &first, &null),
            ("set subclass", &first, &subclass),
            // The last refusal left the map unknown.
            ("exposed map", &first, &plain),
        ] {
            let before = count(REGISTER);
            let refused = register(env, holder, states).unwrap_err();
            assert!(refused.contains("registerBlockStates"), "{what}: {refused}");
            assert_eq!(count(REGISTER), before + 1, "{what}");
            assert_eq!((entries(), count(UNDELIVERED)), (6, 4), "{what}");
            assert_eq!(read_counts(env, 0), [1, 1], "{what}");
            // Each row but the last starts from a map that is known.
            assert!(exposed(Some(what == "set subclass")), "{what}");
        }
        // A selection that is not known yet.
        exposed(Some(false));
        let mixins = |mixins| with(|state| state.backend.host().install_game_mixins(mixins));
        mixins(horizon_native_java::GameMixins::Pending);
        assert_eq!(read_counts(env, 0), [1, 1]);
        assert!(!exposed(None));
        assert!(register(env, &first, &plain).is_err());
        assert_eq!(entries(), 6);
        mixins(horizon_native_java::GameMixins::Absent);
        exposed(Some(false));
        holds(env, 0, 3, &first)?;

        // The game's own private method, called without the invoker, stays counted.
        let direct = env.call_static_method(
            "net/minecraft/world/entity/ai/village/poi/PoiTypes",
            "registerBlockStates",
            "(Lnet/minecraft/core/Holder;Ljava/util/Set;)V",
            &[JValue::Object(&first), JValue::Object(&plain)],
        );
        if direct.is_err() {
            let _ = crate::java_error(env);
        }
        assert!(exposed(None));
        assert_eq!(read_counts(env, 0), [1, 1]);
        Ok(())
    }

    /// The two natives behind WorldWeaver's interface on `PoiType`, with the pack's own Mixin files,
    /// for a mod's own type and for one of the game's.
    /// Leaves the host with that selection.
    fn poi_tags<'l>(env: &mut JNIEnv<'l>, block: &JObject<'l>) -> Result<(), String> {
        use horizon_native_java::{
            ClassFile, GameMixins, LaunchMixinDecisions, SelectedRow, Selection, Supplied,
        };
        use std::collections::{BTreeMap, BTreeSet};
        use std::io::{Cursor, Read};

        const PROBE: &str = "fixture/blocks/PoiStatesProbe";
        const TARGET: &str = "net/minecraft/world/entity/ai/village/poi/PoiType";
        const WOVER: &str = "de/ambertation/wover/poi/mixin/PoiTypeMixin";
        const LOOTR: &str = "noobanidus/mods/lootr/common/mixin/poi/MixinPoiType";
        const EXTENSION: &str = "de/ambertation/wover/poi/api/PoiTypeExtension";
        const UNDELIVERED: &str = "decaf/PoiTypes#<tag not delivered>()V";
        let Some(root) = std::env::var_os("DECAF_BLOCK_CACHE_JARS").map(PathBuf::from) else {
            eprintln!("poi tags not checked: set DECAF_BLOCK_CACHE_JARS to the 26.3 pack");
            return Ok(());
        };
        fn entry(jar: Vec<u8>, name: &str) -> Vec<u8> {
            let mut zip = zip::ZipArchive::new(Cursor::new(jar)).unwrap();
            let mut bytes = Vec::new();
            zip.by_name(name).unwrap().read_to_end(&mut bytes).unwrap();
            bytes
        }
        let jar = |name: &str| std::fs::read(root.join(name)).unwrap();
        let wover = entry(
            jar("worldweaver-26.302.2.jar"),
            "META-INF/jars/wover-block-api-26.302.2.jar",
        );
        let files: BTreeMap<String, Vec<u8>> = [
            (WOVER, wover.clone()),
            (EXTENSION, wover),
            (LOOTR, jar("lootr-fabric-26.3-1.25.42.124.jar")),
        ]
        .into_iter()
        .map(|(name, jar)| (name.to_owned(), entry(jar, &format!("{name}.class"))))
        .collect();

        let total = || with(|state| state.backend.host().unknown_host_call_count());
        let undelivered = || {
            with(|state| {
                state
                    .backend
                    .host()
                    .unknown_host_calls()
                    .into_iter()
                    .find(|(name, _)| name == UNDELIVERED)
                    .map_or(0, |(_, count)| count)
            })
        };
        let made = |env: &mut JNIEnv<'l>, counted: bool| {
            env.call_static_method(
                PROBE,
                "type",
                "(Lnet/minecraft/world/level/block/Block;Z)Ljava/lang/Object;",
                &[JValue::Object(block), JValue::Bool(counted.into())],
            )
            .and_then(|v| v.l())
            .map_err(|_| crate::java_error(env))
        };
        let extended = |env: &mut JNIEnv<'l>, object: &JObject| {
            env.call_static_method(
                "decaf/rt/Bridge",
                "poiExtended",
                "(Ljava/lang/Object;)Z",
                &[JValue::Object(object)],
            )
            .and_then(|v| v.z())
            .map_err(|_| crate::java_error(env))
        };
        let set = |env: &mut JNIEnv<'l>, object: &JObject, tag: &JObject| {
            env.call_static_method(
                "decaf/rt/Bridge",
                "recordPoiTag",
                "(Ljava/lang/Object;Ljava/lang/Object;)Z",
                &[JValue::Object(object), JValue::Object(tag)],
            )
            .and_then(|v| v.z())
            .map_err(|_| crate::java_error(env))
        };

        let kept = made(env, false)?;
        let unread = made(env, true)?;
        let registry = env
            .call_static_method(
                "net/minecraft/core/registries/Registries",
                "$decaf$get$BLOCK",
                "()Lnet/minecraft/resources/ResourceKey;",
                &[],
            )
            .and_then(|v| v.l())
            .map_err(|_| crate::java_error(env))?;
        let tag = env
            .call_static_method(
                PROBE,
                "tag",
                "(Ljava/lang/Object;)Ljava/lang/Object;",
                &[JValue::Object(&registry)],
            )
            .and_then(|v| v.l())
            .map_err(|_| crate::java_error(env))?;
        assert!(!is_placeholder(env, &tag));
        let unknown = super::super::placeholder_value(&MethodRef {
            owner: "example/Source".into(),
            name: "tag".into(),
            descriptor: "()Lnet/minecraft/tags/TagKey;".into(),
        });
        let unknown = super::super::retrying(env, |s, env| {
            s.encode_value(env, unknown.clone(), "Lnet/minecraft/tags/TagKey;")
        })
        .map_err(|fail| format!("{fail:?}"))?;
        let none = JObject::null();

        let vanilla = |env: &mut JNIEnv<'l>, id: &str| {
            let value = Value::Host(HostRef::new(HostKind::VanillaPoiType, id));
            super::super::retrying(env, |s, env| {
                s.encode_value(env, value.clone(), &format!("L{TARGET};"))
            })
            .map_err(|fail| format!("{fail:?}"))
        };
        let armorer = vanilla(env, "minecraft:armorer")?;
        let butcher = vanilla(env, "minecraft:butcher")?;
        assert!(!is_placeholder(env, &armorer) && !is_placeholder(env, &butcher));
        let again = vanilla(env, "minecraft:armorer")?;
        assert!(env.is_same_object(&armorer, &again).unwrap());
        assert!(!env.is_same_object(&armorer, &butcher).unwrap());

        // No launch: no class has the interface.
        for object in [&kept, &armorer] {
            assert!(!extended(env, object)?);
            assert!(!set(env, object, &tag)?);
        }

        let selected: BTreeMap<String, BTreeSet<String>> = [WOVER, LOOTR]
            .map(|mixin| (mixin.to_owned(), [TARGET.to_owned()].into()))
            .into();
        let rows: Vec<SelectedRow> = [WOVER, LOOTR]
            .map(|mixin| SelectedRow {
                mod_id: "pack".into(),
                mixin: mixin.into(),
                targets: vec![TARGET.into()],
            })
            .into();
        let parsed: BTreeMap<&str, ClassFile> = files
            .iter()
            .map(|(name, bytes)| (name.as_str(), ClassFile::parse(bytes).unwrap()))
            .collect();
        let lookup = |name: &str| parsed.get(name);
        let mut selection = Selection::build(&selected, rows, &lookup);
        selection
            .resolve_graph_classes(&lookup, &|name| files.get(name).cloned().map(Supplied::Mod));
        with(|state| {
            let host = state.backend.host();
            host.set_launch_mixin_decisions(
                LaunchMixinDecisions::parse(&[
                    format!("{WOVER}\t1\t{TARGET}"),
                    format!("{LOOTR}\t1\t{TARGET}"),
                ])
                .unwrap(),
            );
            host.install_game_mixins(GameMixins::Selected(selection.into()));
        });

        let before = (total(), undelivered());
        assert!(extended(env, &kept)?);
        // A type whose constructor was counted, another object and null.
        for other in [&unread, block, &none] {
            assert!(!extended(env, other)?);
            assert!(!set(env, other, &tag)?);
        }
        // A counted call's tag, and an object that is no tag.
        for other in [&unknown, block] {
            assert!(!set(env, &kept, other)?);
        }
        assert_eq!((total(), undelivered()), before);
        // Every store is an effect of its own, null included.
        assert!(set(env, &kept, &tag)?);
        assert!(set(env, &kept, &tag)?);
        assert!(set(env, &kept, &none)?);
        assert_eq!((total(), undelivered()), (before.0 + 3, before.1 + 3));

        // The game's own types: the interface and the store, and still no contents.
        let before = (total(), undelivered());
        for object in [&armorer, &butcher] {
            assert!(extended(env, object)?);
            assert!(!set(env, object, &unknown)?);
            assert!(set(env, object, &tag)?);
        }
        assert_eq!((total(), undelivered()), (before.0 + 2, before.1 + 2));
        for (index, name) in ["maxTickets", "validRange", "hashCode"]
            .into_iter()
            .enumerate()
        {
            assert!(
                env.call_method(&armorer, name, "()I", &[]).is_err(),
                "{name}"
            );
            let _ = crate::java_error(env);
            assert_eq!(total(), before.0 + 3 + index, "{name}");
        }
        assert_eq!(undelivered(), before.1 + 2);
        Ok(())
    }

    /// The read of `TYPE_BY_STATE` that only a put receives (`PutReceivers`): it counts itself when a
    /// put cannot be kept now, and else its put counts it when that is not kept. Run after
    /// `poi_map_writes`.
    fn poi_map_receivers<'l>(env: &mut JNIEnv<'l>, block: &JObject<'l>) -> Result<(), String> {
        const PROBE: &str = "fixture/blocks/PoiStatesProbe";
        const BLOCK: &str = "Lnet/minecraft/world/level/block/Block;";
        const READ: &str =
            "net/minecraft/world/entity/ai/village/poi/PoiTypes#TYPE_BY_STATE:Ljava/util/Map;";
        const WRITE: &str = "net/minecraft/world/entity/ai/village/poi/PoiTypes#TYPE_BY_STATE.put(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;";
        let count = |key: &str| {
            with(|state| {
                state
                    .backend
                    .host()
                    .unknown_host_calls()
                    .into_iter()
                    .find(|(name, _)| name == key)
                    .map_or(0, |(_, count)| count)
            })
        };
        let flags = |exposed: bool, replaced: bool| {
            with(|state| {
                state.backend.poi_map_exposed = exposed;
                state.backend.poi_map_replaced = replaced;
            })
        };
        let mixins = |mixins| with(|state| state.backend.host().install_game_mixins(mixins));
        let object = |env: &mut JNIEnv<'l>, name: &str| {
            env.call_static_method(PROBE, name, "()Ljava/lang/Object;", &[])
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))
        };
        // How many reads one read counts, and its value.
        let read = |env: &mut JNIEnv<'l>| {
            let before = count(READ);
            let map = object(env, "receiver")?;
            assert!(is_placeholder(env, &map));
            Ok::<_, String>((count(READ) - before, map))
        };
        // Whether the put is kept, and how many reads it counts.
        let put = |env: &mut JNIEnv<'l>, map: &JObject, at: i32, holder: &JObject| {
            let before = count(READ);
            let kept = env
                .call_static_method(
                    PROBE,
                    "put",
                    format!("(Ljava/lang/Object;{BLOCK}ILjava/lang/Object;)Ljava/lang/Object;"),
                    &[
                        JValue::Object(map),
                        JValue::Object(block),
                        JValue::Int(at),
                        JValue::Object(holder),
                    ],
                )
                .is_ok();
            if !kept {
                let _ = crate::java_error(env);
            }
            (kept, count(READ) - before)
        };
        let holder = object(env, "holder")?;
        let none = JObject::null();

        // Outside the entrypoints before the freeze the read may be what initializes the class.
        flags(false, false);
        with(|state| state.set_entity_type_phase(None));
        assert_eq!(read(env)?.0, 1, "between entrypoints");
        with(|state| state.open_entity_types_for_test());
        // In another thread's task: that put would race with the game's own.
        let session = with(|state| state.session_id);
        let before = count(READ);
        assert!(super::super::enter_task_window(
            session,
            71,
            Vec::new(),
            "fixture".into(),
            "worker".into(),
        ));
        let map = object(env, "receiver")?;
        assert!(super::super::exit_task_window(session, 71).is_some());
        assert!(is_placeholder(env, &map));
        assert_eq!(count(READ) - before, 1, "worker");

        let (counted, map) = read(env)?;
        assert_eq!(counted, 0);
        assert_eq!(put(env, &map, 14, &holder), (true, 0));
        env.call_static_method(
            PROBE,
            "holds",
            format!("({BLOCK}IILjava/lang/Object;)V"),
            &[
                JValue::Object(block),
                JValue::Int(14),
                JValue::Int(15),
                JValue::Object(&holder),
            ],
        )
        .map_err(|_| crate::java_error(env))?;
        assert!(!with(|state| state.backend.poi_map_exposed));

        // A write the game makes and the bridge does not: the read counts, once.
        for (what, at, value) in [
            ("null state", -1, &holder),
            ("not a state", -2, &holder),
            ("null holder", 14, &none),
            ("placeholder", 14, &map),
        ] {
            flags(false, false);
            let (counted, refused) = read(env)?;
            assert_eq!(counted, 0, "{what}");
            assert_eq!(put(env, &refused, at, value), (false, 1), "{what}");
            assert_eq!(put(env, &refused, at, value), (false, 0), "{what}, again");
        }

        // What the arguments do in between.
        flags(false, false);
        let (counted, map) = read(env)?;
        assert_eq!(counted, 0);
        flags(true, true);
        assert_eq!(put(env, &map, 14, &holder), (false, 1), "replaced since");
        flags(false, false);
        let (counted, map) = read(env)?;
        assert_eq!(counted, 0);
        mixins(horizon_native_java::GameMixins::Pending);
        assert_eq!(put(env, &map, 14, &holder), (false, 1), "Mixins since");
        mixins(horizon_native_java::GameMixins::Absent);
        flags(false, false);
        let (counted, map) = read(env)?;
        assert_eq!(counted, 0);
        flags(true, false);
        let writes = count(WRITE);
        assert_eq!(put(env, &map, 14, &holder), (true, 0), "unseen since");
        assert_eq!(count(WRITE), writes + 1);

        // Known at the read.
        for (what, exposed, replaced, pending) in [
            ("unseen", true, false, false),
            ("replaced", false, true, false),
            ("Mixins", false, false, true),
        ] {
            flags(exposed, replaced);
            if pending {
                mixins(horizon_native_java::GameMixins::Pending);
            }
            assert_eq!(read(env)?.0, 1, "{what}");
            mixins(horizon_native_java::GameMixins::Absent);
        }
        flags(false, false);
        with(|state| {
            state.set_entity_type_phase(None);
            state.install_delayed_freeze(false);
        });
        Ok(())
    }

    /// `TYPE_BY_STATE.put` on the map a class tweaker's counted read hands out. It shares
    /// `registerBlockStates`' entries. States 10 and up have no entry yet.
    fn poi_map_writes<'l>(env: &mut JNIEnv<'l>, block: &JObject<'l>) -> Result<(), String> {
        const PROBE: &str = "fixture/blocks/PoiStatesProbe";
        const BLOCK: &str = "Lnet/minecraft/world/level/block/Block;";
        const POI: &str = "net/minecraft/world/entity/ai/village/poi/PoiTypes";
        const REGISTER_DESC: &str = "(Lnet/minecraft/core/Holder;Ljava/util/Set;)V";
        let count = |key: &str| {
            with(|state| {
                state
                    .backend
                    .host()
                    .unknown_host_calls()
                    .into_iter()
                    .find(|(name, _)| name == key)
                    .map_or(0, |(_, count)| count)
            })
        };
        let undelivered = || count("decaf/PoiTypes#<states not delivered>()V");
        let unknown_puts = || {
            count(&format!(
                "{POI}#TYPE_BY_STATE.put(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;"
            ))
        };
        let reads = || count(&format!("{POI}#TYPE_BY_STATE:Ljava/util/Map;"));
        let entries = || with(|state| state.item_values.poi_map.len());
        // Sets both flags and answers what they were.
        let flags = |exposed: bool, replaced: bool| {
            with(|state| {
                (
                    std::mem::replace(&mut state.backend.poi_map_exposed, exposed),
                    std::mem::replace(&mut state.backend.poi_map_replaced, replaced),
                )
            })
        };
        let exposed = || with(|state| state.backend.poi_map_exposed);
        let object = |env: &mut JNIEnv<'l>, name: &str| {
            env.call_static_method(PROBE, name, "()Ljava/lang/Object;", &[])
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))
        };
        let put = |env: &mut JNIEnv<'l>, map: &JObject, at: i32, holder: &JObject| {
            env.call_static_method(
                PROBE,
                "put",
                format!("(Ljava/lang/Object;{BLOCK}ILjava/lang/Object;)Ljava/lang/Object;"),
                &[
                    JValue::Object(map),
                    JValue::Object(block),
                    JValue::Int(at),
                    JValue::Object(holder),
                ],
            )
            .and_then(|v| v.l())
            .map_err(|_| crate::java_error(env))
        };
        let holds = |env: &mut JNIEnv<'l>, at: i32, holder: &JObject| {
            env.call_static_method(
                PROBE,
                "holds",
                format!("({BLOCK}IILjava/lang/Object;)V"),
                &[
                    JValue::Object(block),
                    JValue::Int(at),
                    JValue::Int(at + 1),
                    JValue::Object(holder),
                ],
            )
            .map(|_| ())
            .map_err(|_| crate::java_error(env))
        };
        let register = |env: &mut JNIEnv<'l>, at: i32, holder: &JObject| {
            let kind = env.new_string("plain").unwrap();
            let states = env
                .call_static_method(
                    PROBE,
                    "states",
                    format!("({BLOCK}IILjava/lang/String;)Ljava/lang/Object;"),
                    &[
                        JValue::Object(block),
                        JValue::Int(at),
                        JValue::Int(at + 1),
                        JValue::Object(&kind),
                    ],
                )
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            let site = env.new_string("fixture").unwrap();
            env.call_static_method(
                "decaf/rt/Bridge",
                "registerPoiStates",
                "(Ljava/lang/Object;Ljava/lang/Object;Ljava/lang/String;)V",
                &[
                    JValue::Object(holder),
                    JValue::Object(&states),
                    JValue::Object(&site),
                ],
            )
            .map(|_| ())
            .map_err(|_| crate::java_error(env))
        };

        flags(false, false);
        let (first, second, third) = (
            object(env, "holder")?,
            object(env, "holder")?,
            object(env, "holder")?,
        );
        let base = (entries(), undelivered(), reads());
        let map = object(env, "map")?;
        assert!(is_placeholder(env, &map));
        assert_eq!(
            (entries(), undelivered(), reads()),
            (base.0, base.1, base.2 + 1)
        );
        assert!(!exposed(), "a followed read hands out nothing unseen");

        // The previous holder is the mod's own object, or known to be none.
        assert!(put(env, &map, 10, &first)?.is_null());
        holds(env, 10, &first)?;
        let was = put(env, &map, 10, &second)?;
        assert!(env.is_same_object(&was, &first).unwrap());
        holds(env, 10, &second)?;
        assert_eq!((entries(), undelivered()), (base.0 + 1, base.1 + 2));
        // `registerBlockStates` finds the entry, replaces its holder and throws, and the map sees
        // that write in turn.
        assert!(register(env, 10, &third).is_err());
        assert!(!exposed());
        let was = put(env, &map, 10, &first)?;
        assert!(env.is_same_object(&was, &third).unwrap());
        register(env, 11, &second)?;
        let was = put(env, &map, 11, &first)?;
        assert!(env.is_same_object(&was, &second).unwrap());
        assert_eq!(unknown_puts(), 0);

        // Operands that are not modelled write nothing, and the map is unseen from there.
        let unknown = super::super::placeholder_value(&MethodRef {
            owner: "example/Source".into(),
            name: "holder".into(),
            descriptor: "()Lnet/minecraft/core/Holder;".into(),
        });
        let unknown = super::super::retrying(env, |s, env| {
            s.encode_value(env, unknown.clone(), "Lnet/minecraft/core/Holder;")
        })
        .map_err(|fail| format!("{fail:?}"))?;
        let none = JObject::null();
        let before = (entries(), undelivered());
        for (what, at, holder, names) in [
            ("null state", -1, &first, "TYPE_BY_STATE"),
            ("not a state", -2, &first, "TYPE_BY_STATE"),
            ("null holder", 12, &none, "TYPE_BY_STATE"),
            ("not a holder", 12, &map, "TYPE_BY_STATE"),
            ("counted holder", 12, &unknown, "example/Source#holder"),
        ] {
            let refused = put(env, &map, at, holder).unwrap_err();
            assert!(
                refused.contains("java/util/Map#put") && refused.contains(names),
                "{what}: {refused}"
            );
            assert_eq!((entries(), undelivered()), before, "{what}");
            assert_eq!(flags(false, false), (true, false), "{what}");
        }
        for what in [
            "get",
            "containsKey",
            "size",
            "remove",
            "clear",
            "putIfAbsent",
            "putAll",
            "entrySet",
            "copy",
            "replaceAll",
        ] {
            let name = env.new_string(what).unwrap();
            let refused = env
                .call_static_method(
                    PROBE,
                    "use",
                    format!("(Ljava/lang/Object;{BLOCK}Ljava/lang/String;)V"),
                    &[
                        JValue::Object(&map),
                        JValue::Object(block),
                        JValue::Object(&name),
                    ],
                )
                .map(|_| ())
                .map_err(|_| crate::java_error(env))
                .unwrap_err();
            assert!(refused.contains("TYPE_BY_STATE"), "{what}: {refused}");
            assert_eq!((entries(), undelivered()), before, "{what}");
            assert_eq!(flags(false, false), (true, false), "{what}");
        }
        // The game's code may write the map it is given.
        with(|state| state.decode_value(env, &map, "Ljava/util/Map;").map(|_| ()))
            .map_err(|fail| format!("{fail:?}"))?;
        assert!(exposed());

        // Unseen writes leave the effect of a put known, and only its answer unknown.
        let was = put(env, &map, 12, &first)?;
        assert!(is_placeholder(env, &was));
        assert_eq!((entries(), undelivered()), (before.0 + 1, before.1 + 1));
        assert_eq!(unknown_puts(), 1);
        let was = put(env, &map, 12, &second)?;
        assert!(is_placeholder(env, &was));
        assert_eq!(unknown_puts(), 2);
        assert!(register(env, 13, &first).is_err());
        assert_eq!(entries(), before.0 + 1);

        // Another session's map, an unread selection, and a field a mod stored.
        flags(false, false);
        let session = with(|state| state.session_id as i64);
        let previous = env
            .new_object_array(1, "java/lang/Object", JObject::null())
            .unwrap();
        for (session, answer) in [(session + 1, 0), (0, 0), (session, 1)] {
            let state = env
                .call_static_method(
                    PROBE,
                    "state",
                    format!("({BLOCK}I)Ljava/lang/Object;"),
                    &[JValue::Object(block), JValue::Int(15)],
                )
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            let put = env
                .call_static_method(
                    "decaf/rt/Bridge",
                    "recordPoiPut",
                    "(JLjava/lang/Object;Ljava/lang/Object;[Ljava/lang/Object;)I",
                    &[
                        JValue::Long(session),
                        JValue::Object(&state),
                        JValue::Object(&first),
                        JValue::Object(&previous),
                    ],
                )
                .and_then(|v| v.i())
                .map_err(|_| crate::java_error(env))?;
            assert_eq!(put, answer);
        }
        let mixins = |mixins| with(|state| state.backend.host().install_game_mixins(mixins));
        mixins(horizon_native_java::GameMixins::Pending);
        assert!(put(env, &map, 14, &first).is_err());
        mixins(horizon_native_java::GameMixins::Absent);
        assert_eq!(flags(false, false), (true, false));
        env.call_static_method(PROBE, "replace", "()V", &[])
            .map_err(|_| crate::java_error(env))?;
        let before = entries();
        assert!(put(env, &map, 14, &first).is_err());
        assert_eq!(entries(), before);
        assert_eq!(flags(false, false), (true, true));

        // A widened call counted at the mod's site returns, and the game would have written.
        let [owner, name, desc] =
            [POI, "registerBlockStates", REGISTER_DESC].map(|text| env.new_string(text).unwrap());
        env.call_static_method(
            "decaf/rt/sandbox/Boundary",
            "countTrusted",
            "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)V",
            &[
                JValue::Object(&owner),
                JValue::Object(&name),
                JValue::Object(&desc),
            ],
        )
        .map_err(|_| crate::java_error(env))?;
        assert!(exposed());
        Ok(())
    }

    #[test]
    fn the_poi_map_key_is_the_counted_reads_own() {
        let read = MethodRef {
            owner: "net/minecraft/world/entity/ai/village/poi/PoiTypes".into(),
            name: "TYPE_BY_STATE".into(),
            descriptor: ":Ljava/util/Map;".into(),
        };
        assert_eq!(
            super::super::placeholder_key(&read),
            super::super::poi_types::MAP_KEY
        );
    }

    #[test]
    fn only_members_that_write_or_hand_out_the_poi_map_expose_it() {
        let member = |owner: &str, name: &str| MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: "()V".into(),
        };
        let poi_types = "net/minecraft/world/entity/ai/village/poi/PoiTypes";
        for name in [
            "TYPE_BY_STATE",
            "register",
            "registerBlockStates",
            "bootstrap",
        ] {
            assert!(super::super::poi_types::exposes(&member(poi_types, name)));
            assert!(!super::super::poi_types::exposes(&member(
                "demo/PoiTypes",
                name
            )));
        }
        for name in ["forState", "hasPoi", "getBlockStates", "ARMORER"] {
            assert!(!super::super::poi_types::exposes(&member(poi_types, name)));
        }
        let helper = "net/fabricmc/fabric/api/object/builder/v1/world/poi/PoiHelper";
        assert!(super::super::poi_types::exposes(&member(
            helper, "register"
        )));
        assert!(!super::super::poi_types::exposes(&member(
            helper,
            "bootstrap"
        )));
    }

    #[test]
    #[ignore = "requires pinned Fabric DECAF_MODMETA_SHIMS and DECAF_SCAN_LIBS_CP"]
    fn verified_custom_property_factory_graph() {
        let dir = PathBuf::from(std::env::var_os("DECAF_MODMETA_SHIMS").unwrap());
        let Some((vm, out)) =
            bridge_fixture_with_shims("verified_custom_property_factory_graph", Some(&dir))
        else {
            return;
        };
        let mut attachment = vm.attach().unwrap();
        // SAFETY: every local reference remains inside this attachment.
        let mut env = unsafe { attachment.raw_env() };
        crate::sandbox::register(&mut env).unwrap();
        super::super::scope(&mut env, |env| {
            let facts = Facts::read(dir.join("facts.txt").to_str().unwrap())?;
            let mut host = StdHost::with_counted_history();
            let sample = "fixture/blocks/FactoryBlock";
            let bounds = env
                .call_static_method("decaf/rt/IntegerBoundsProbe", "verify", "()V", &[])
                .map_err(|_| crate::java_error(env));
            assert!(bounds.is_ok(), "literal bounds: {bounds:?}");
            let numbers = env
                .call_static_method("decaf/rt/BlockNumbersProbe", "verify", "()V", &[])
                .map_err(|_| crate::java_error(env));
            assert!(numbers.is_ok(), "literal block numbers: {numbers:?}");
            let numbers = env
                .call_static_method("decaf/rt/ToolNumbersProbe", "verify", "()V", &[])
                .map_err(|_| crate::java_error(env));
            assert!(numbers.is_ok(), "literal tool numbers: {numbers:?}");
            let turns = env
                .call_static_method("decaf/rt/ShapeTurnsProbe", "verify", "()V", &[])
                .map_err(|_| crate::java_error(env));
            assert!(turns.is_ok(), "constant shapes turned: {turns:?}");
            let puts = env
                .call_static_method("decaf/rt/PutReceiversProbe", "verify", "()V", &[])
                .map_err(|_| crate::java_error(env));
            assert!(puts.is_ok(), "map reads only a put receives: {puts:?}");
            let states = env
                .call_static_method("decaf/rt/StateLiteralsProbe", "verify", "()V", &[])
                .map_err(|_| crate::java_error(env));
            assert!(states.is_ok(), "literal block state values: {states:?}");
            let classes = [
                "",
                "$Mode",
                "$Axis",
                "$Impure",
                "$Parent",
                "$Leaf",
                "$Child",
                "$Dyed",
                "$Large",
                "$Slot",
                "$Terminal",
                "$Cable",
                "$OddSet",
                "$OwnGetter",
                "$Arrayed",
                "$Shelf",
                "$Borrowed",
                "$Holes",
                "$Short",
                "$Wide",
            ]
            .map(|suffix| {
                horizon_native_java::ClassFile::parse(
                    &std::fs::read(out.join(format!("{sample}{suffix}.class"))).unwrap(),
                )
                .unwrap()
            });
            host.link_classes("fixture", classes).unwrap();
            let _session = install(State::try_new(host, facts)?);
            let props = "net/minecraft/world/level/block/state/BlockBehaviour$Properties";
            let builder = env
                .call_static_method(props, "of", format!("()L{props};"), &[])
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            with(|state| {
                let value = state
                    .decode_value(env, &builder, &format!("L{props};"))
                    .unwrap();
                let host = state.backend.host();
                let key = host
                    .get_static(
                        &route(
                            "net/minecraft/core/registries/Registries",
                            "BLOCK",
                            "Lnet/minecraft/resources/ResourceKey;",
                            RouteKind::StaticField,
                        )
                        .member,
                    )
                    .unwrap();
                host.invoke_instance(
                    &route(
                        props,
                        "setId",
                        &format!("(Lnet/minecraft/resources/ResourceKey;)L{props};"),
                        RouteKind::Virtual,
                    )
                    .member,
                    &value,
                    &[key],
                )
                .unwrap();
            });
            let factory = env
                .new_object(sample, format!("(L{props};)V"), &[JValue::Object(&builder)])
                .map_err(|_| crate::java_error(env));
            assert!(factory.is_ok(), "factory property graph: {factory:?}");
            let dyed = env
                .new_object(
                    format!("{sample}$Dyed"),
                    format!("(L{props};)V"),
                    &[JValue::Object(&builder)],
                )
                .map_err(|_| crate::java_error(env));
            assert!(dyed.is_ok(), "verified dye graph must construct: {dyed:?}");
            let large = env
                .new_object(
                    format!("{sample}$Large"),
                    format!("(L{props};)V"),
                    &[JValue::Object(&builder)],
                )
                .map_err(|_| crate::java_error(env));
            assert!(large.is_ok(), "lazy graph must construct: {large:?}");
            // The definition holds exactly the states the constructor named:
            // any(), `last`, and the two states between them on each of the
            // two ways there. None of the other 10234 exists.
            let list = "Lcom/google/common/collect/ImmutableList;";
            let definition = horizon_native_java::hotspot_api::blocks::DEFINITION;
            let mut cell = env
                .get_field(
                    large.as_ref().unwrap(),
                    "stateDefinition",
                    format!("L{definition};"),
                )
                .and_then(|v| v.l())
                .and_then(|def| env.get_field(&def, "states", list))
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            let mut held = 0;
            while env
                .call_method(&cell, "size", "()I", &[])
                .and_then(|v| v.i())
                .map_err(|_| crate::java_error(env))?
                == 2
            {
                held += 1;
                cell = env
                    .call_method(&cell, "get", "(I)Ljava/lang/Object;", &[JValue::Int(1)])
                    .and_then(|v| v.l())
                    .map_err(|_| crate::java_error(env))?;
            }
            assert_eq!(held, 6);
            failed_lazy_links_leave_no_handle(env, large.as_ref().unwrap())?;
            // A second block, whose definition the helper materializes again.
            let relinked = env
                .new_object(
                    format!("{sample}$Large"),
                    format!("(L{props};)V"),
                    &[JValue::Object(&builder)],
                )
                .map_err(|_| crate::java_error(env))?;
            failed_lazy_definitions_leave_no_handle(env, &relinked)?;
            let child = env
                .new_object(
                    format!("{sample}$Child"),
                    format!("(L{props};)V"),
                    &[JValue::Object(&builder)],
                )
                .map_err(|_| crate::java_error(env));
            assert!(child.is_ok(), "inherited property graph: {child:?}");
            // Tom's Storage's terminal: a label declared without `final`.
            let terminal = env
                .new_object(
                    format!("{sample}$Terminal"),
                    format!("(L{props};)V"),
                    &[JValue::Object(&builder)],
                )
                .map_err(|_| crate::java_error(env));
            assert!(terminal.is_ok(), "settled label graph: {terminal:?}");
            // Eager and lazy lists: order, identity, and no chain cell in them.
            // Before `arrays`, which renames one of Arrayed's properties.
            let possible = env
                .call_static_method(
                    sample,
                    "possibleStates",
                    format!("(L{props};)V"),
                    &[JValue::Object(&builder)],
                )
                .map_err(|_| crate::java_error(env));
            assert!(possible.is_ok(), "possible states: {possible:?}");
            // VillagersPlus's alchemist table: elements of a static array.
            let arrays = env
                .call_static_method(
                    sample,
                    "arrays",
                    format!("(L{props};)V"),
                    &[JValue::Object(&builder)],
                )
                .map_err(|_| crate::java_error(env));
            assert!(arrays.is_ok(), "array element graph: {arrays:?}");
            // VillagersPlus's PoiTypes.getBlockStates: an eager, a lazy, the largest lazy and a
            // one-property block, each new, so this read is the first of its list.
            let poi_types = "net/minecraft/world/entity/ai/village/poi/PoiTypes";
            let plain = "net/minecraft/world/level/block/Block";
            let block_states = format!("(L{plain};)Ljava/util/Set;");
            for (suffix, size) in [
                ("", 96),
                ("$Arrayed", 256),
                ("$Large", 10240),
                ("$Terminal", 2),
            ] {
                let made = env
                    .new_object(
                        format!("{sample}{suffix}"),
                        format!("(L{props};)V"),
                        &[JValue::Object(&builder)],
                    )
                    .map_err(|_| crate::java_error(env))?;
                let calls = with(|state| state.backend.host_calls);
                let mut sets = Vec::new();
                for _ in 0..2 {
                    sets.push(
                        env.call_static_method(
                            poi_types,
                            "getBlockStates",
                            &block_states,
                            &[JValue::Object(&made)],
                        )
                        .and_then(|v| v.l())
                        .map_err(|_| crate::java_error(env))?,
                    );
                }
                assert!(with(|state| state.backend.host_calls) >= calls + 2);
                let checked = env
                    .call_static_method(
                        sample,
                        "poiBlockStates",
                        format!("(L{plain};Ljava/util/Set;Ljava/util/Set;I)V"),
                        &[
                            JValue::Object(&made),
                            JValue::Object(&sets[0]),
                            JValue::Object(&sets[1]),
                            JValue::Int(size),
                        ],
                    )
                    .map_err(|_| crate::java_error(env));
                assert!(checked.is_ok(), "poi block states {suffix}: {checked:?}");
            }
            for (name, class) in [
                ("ACTIVE", super::super::BOOLEAN_PROPERTY),
                ("PHASE", super::super::INTEGER_PROPERTY),
                ("MODE", super::super::ENUM_PROPERTY),
                ("AXIS", super::super::ENUM_PROPERTY),
                ("ALT", super::super::ENUM_PROPERTY),
                ("ORIENTATION", super::super::ENUM_PROPERTY),
                ("HALF", super::super::ENUM_PROPERTY),
            ] {
                let ty = format!("L{class};");
                let obj = env
                    .get_static_field(sample, name, &ty)
                    .and_then(|v| v.l())
                    .map_err(|_| crate::java_error(env))?;
                with(|state| {
                    let value = state.decode_value(env, &obj, &ty).unwrap();
                    let Value::Host(h) = &value else { panic!() };
                    assert!(h.property_created_in(state.session_id));
                    assert!(
                        !state
                            .session_pins
                            .contains_key(&state.handles.id(&value).unwrap())
                    );
                    let other = Value::Host(HostRef::new(h.kind(), h.key()));
                    assert!(matches!(
                        state.encode_value(env, other, &ty),
                        Err(Fail::Refuse(_))
                    ));
                });
            }
            assert_eq!(
                with(|state| state.backend.host().unknown_host_call_count()),
                0
            );
            let name = env.new_string("bad").unwrap();
            let class = super::super::INTEGER_PROPERTY;
            with(|state| {
                let raw = env
                    .new_object_array(3, "java/lang/Object", JObject::null())
                    .unwrap();
                env.set_object_array_element(&raw, 0, &name).unwrap();
                let zero = super::super::boxed_int(env, 0).unwrap();
                let two = super::super::boxed_int(env, 2).unwrap();
                env.set_object_array_element(&raw, 1, &zero).unwrap();
                env.set_object_array_element(&raw, 2, &two).unwrap();
                assert!(state.property_operands(env, &raw, 3).unwrap());
                assert!(!state.property_operands(env, &raw, 1).unwrap());
                let forged = super::super::boxed_bool(env, false).unwrap();
                env.set_object_array_element(&raw, 1, &forged).unwrap();
                assert!(!state.property_operands(env, &raw, 3).unwrap());
                for (owner, expected) in [(class, true), ("java/lang/String", false)] {
                    let ty = env.new_string(owner).unwrap();
                    assert_eq!(
                        env.call_static_method(
                            "decaf/rt/Carriers",
                            "isCapturedBlockStateProperty",
                            "(Ljava/lang/String;)Z",
                            &[JValue::Object(&ty)]
                        )
                        .unwrap()
                        .z()
                        .unwrap(),
                        expected
                    );
                }
            });
            let _ = env.call_static_method(
                class,
                "create",
                format!("(Ljava/lang/String;II)L{class};"),
                &[JValue::Object(&name), JValue::Int(-1), JValue::Int(2)],
            );
            if env.exception_check().unwrap() {
                env.exception_clear().unwrap()
            }
            assert_eq!(
                with(|state| state.backend.host().unknown_host_call_count()),
                1
            );
            // The getter writes a field. Decline before running it, retaining
            // the original unsupported-factory count.
            let mode = env.find_class(format!("{sample}$Mode")).unwrap();
            let wrong = env.new_string("0".repeat(64)).unwrap();
            assert!(
                !env.call_static_method(
                    "decaf/rt/Carriers",
                    "isPropertyEnum",
                    "(Ljava/lang/Class;Ljava/lang/String;)Z",
                    &[JValue::Object(&mode), JValue::Object(&wrong)]
                )
                .unwrap()
                .z()
                .unwrap()
            );
            let impure = env.find_class(format!("{sample}$Impure")).unwrap();
            let class = super::super::ENUM_PROPERTY;
            let _ = env.call_static_method(
                class,
                "create",
                format!("(Ljava/lang/String;Ljava/lang/Class;)L{class};"),
                &[JValue::Object(&name), JValue::Object(&impure)],
            );
            if env.exception_check().unwrap() {
                env.exception_clear().unwrap()
            }
            assert_eq!(
                with(|state| state.backend.host().unknown_host_call_count()),
                2
            );
            let _ = env.call_static_method(sample, "badConstants", "()V", &[]);
            if env.exception_check().unwrap() {
                env.exception_clear().unwrap()
            }
            assert_eq!(
                with(|state| state.backend.host().unknown_host_call_count()),
                3
            );
            // What the loader's rewritten getstatic would read for the cable.
            for (name, input) in [("WATERLOGGED", "wet"), ("DOWN", "down")] {
                let class = super::super::BOOLEAN_PROPERTY;
                let desc = format!("L{class};");
                let property = env
                    .call_static_method(
                        "net/minecraft/world/level/block/state/properties/BlockStateProperties",
                        format!("$decaf$get${name}"),
                        format!("(){desc}"),
                        &[],
                    )
                    .and_then(|v| v.l())
                    .map_err(|_| crate::java_error(env))?;
                let field = env
                    .get_static_field_id(sample, input, &desc)
                    .map_err(|_| crate::java_error(env))?;
                env.set_static_field(sample, field, JValue::Object(&property))
                    .map_err(|_| crate::java_error(env))?;
            }
            assert_eq!(
                with(|state| state.backend.host().unknown_host_call_count()),
                3
            );
            // PipeBlock's constructor stays counted (its shapes are not modelled),
            // but it proves the definition its subclass declares.
            let cable = env
                .new_object(
                    format!("{sample}$Cable"),
                    format!("(L{props};)V"),
                    &[JValue::Object(&builder)],
                )
                .map_err(|_| crate::java_error(env));
            assert!(cable.is_ok(), "pipe definition: {cable:?}");
            assert_eq!(
                with(|state| state.backend.host().unknown_host_call_count()),
                4
            );
            // An array the bridge cannot read exactly publishes no definition.
            // Each such block counts its one definition read, as before; the
            // answered ones count nothing.
            let block = "net/minecraft/world/level/block/Block";
            let definition = horizon_native_java::hotspot_api::blocks::DEFINITION;
            let mut count = 4;
            for (step, suffix, known) in [
                ("", "$Borrowed", false), // holder not initialized
                ("initializeShelf", "$Borrowed", true),
                ("", "$Holes", false), // null element
                ("duplicateHoles", "$Holes", false),
                ("fillHoles", "$Holes", true),
                ("", "$Short", false), // index past the end
                ("", "$Wide", false),  // BooleanProperty[] in a Property[] field
            ] {
                if !step.is_empty() {
                    env.call_static_method(sample, step, "()V", &[])
                        .map_err(|_| crate::java_error(env))?;
                }
                let made = env
                    .new_object(
                        format!("{sample}{suffix}"),
                        format!("(L{props};)V"),
                        &[JValue::Object(&builder)],
                    )
                    .map_err(|_| crate::java_error(env))?;
                let read = env
                    .call_static_method(
                        block,
                        "$decaf$get$stateDefinition",
                        format!("(L{block};)L{definition};"),
                        &[JValue::Object(&made)],
                    )
                    .and_then(|v| v.l());
                if env.exception_check().unwrap() {
                    env.exception_clear().unwrap();
                }
                let answered = match read {
                    Ok(object) => !object.is_null() && !is_placeholder(env, &object),
                    Err(_) => false,
                };
                assert_eq!(answered, known, "{step} {suffix}");
                count += usize::from(!known);
                assert_eq!(
                    with(|state| state.backend.host().unknown_host_call_count()),
                    count,
                    "{step} {suffix}"
                );
            }
            // A set the bridge cannot copy without running mod code, one the game itself would
            // refuse, and a record or state a Mixin may have changed keep the counted constructor.
            let poi_type_counts = |env: &mut JNIEnv, kind: &str| {
                let kind = env.new_string(kind).unwrap();
                let before = with(|state| state.backend.host().unknown_host_call_count());
                let made = env.call_static_method(
                    sample,
                    "poiTypeOf",
                    format!("(Ljava/lang/String;L{block};)V"),
                    &[
                        JValue::Object(&kind),
                        JValue::Object(large.as_ref().unwrap()),
                    ],
                );
                if made.is_err() {
                    let _ = crate::java_error(env);
                }
                with(|state| state.backend.host().unknown_host_call_count()) - before
            };
            assert_eq!(poi_type_counts(env, "states"), 0);
            assert_eq!(poi_type_counts(env, "subclass"), 1);
            assert_eq!(poi_type_counts(env, "null"), 1);
            // PoiTypes.getBlockStates: null, a block with its own getter and an unread
            // selection each keep the counted call.
            let own_getter = env
                .new_object(
                    format!("{sample}$OwnGetter"),
                    format!("(L{props};)V"),
                    &[JValue::Object(&builder)],
                )
                .map_err(|_| crate::java_error(env))?;
            let block_states_counts = |env: &mut JNIEnv, of: &JObject| {
                let before = with(|state| state.backend.host().unknown_host_call_count());
                let made = env.call_static_method(
                    "net/minecraft/world/entity/ai/village/poi/PoiTypes",
                    "getBlockStates",
                    format!("(L{block};)Ljava/util/Set;"),
                    &[JValue::Object(of)],
                );
                if made.is_err() {
                    let _ = crate::java_error(env);
                }
                with(|state| state.backend.host().unknown_host_call_count()) - before
            };
            assert_eq!(block_states_counts(env, large.as_ref().unwrap()), 0);
            assert_eq!(block_states_counts(env, &JObject::null()), 1);
            assert_eq!(block_states_counts(env, &own_getter), 1);
            let block_object = large.as_ref().unwrap();
            poi_state_writes(env, block_object)?;
            poi_map_writes(env, block_object)?;
            poi_map_receivers(env, block_object)?;
            poi_tags(env, block_object)?;
            with(|state| {
                state
                    .backend
                    .host()
                    .install_game_mixins(horizon_native_java::GameMixins::Pending)
            });
            assert!(poi_type_counts(env, "states") > 0);
            assert!(block_states_counts(env, large.as_ref().unwrap()) > 0);
            assert_eq!(
                env.get_static_field(sample, "observations", "I")
                    .unwrap()
                    .i()
                    .unwrap(),
                0
            );
            Ok(())
        })
        .unwrap();
        attachment.detach().unwrap();
        // SAFETY: no active session or attached thread remains.
        unsafe { vm.destroy() }.unwrap();
        std::fs::remove_dir_all(out).unwrap();
    }

    #[test]
    fn verified_block_default_cannot_fall_back_to_an_empty_definition() {
        let mut state = State::new(StdHost::with_counted_history(), Facts::default());
        let getter = route(
            "net/minecraft/world/level/block/Block",
            "defaultBlockState",
            "()Lnet/minecraft/world/level/block/state/BlockState;",
            RouteKind::Virtual,
        );
        let id = state.routes.link(getter).unwrap();
        let route = Arc::clone(state.routes.get(id).unwrap());
        state.ensure_models_bound().unwrap();
        let block = Value::Host(HostRef::new(HostKind::JarObject, "demo/WallBlock#01"));
        let result = state.backend.dispatch(&route, Some(&block), &[], &[]);
        assert!(matches!(result, Err(Fail::Counted)), "{result:?}");
        assert_eq!(state.unknown_count(), 1);
    }

    #[test]
    fn verified_block_carriers_require_real_graphs() {
        use horizon_native_java::hotspot_api::blocks::{DEFINITION, STATE};
        let mut facts = Facts::default();
        for class in [DEFINITION, STATE] {
            facts.insert_class(class, Shim::default());
        }
        let mut state = State::new(StdHost::with_counted_history(), facts);
        for (kind, key) in [
            (HostKind::JvmBlockDefinition, "demo/Block#01"),
            (
                HostKind::JvmBlockState,
                "blockstate/demo/Block#01[lit=true]",
            ),
        ] {
            let fake = HostRef::new(kind, key);
            assert!(!fake.canonical());
            assert!(state.exact_shim_class(&fake).is_none());
            assert!(super::super::requires_exact_shim(kind));
            assert!(!state.should_session_pin(&Value::Host(fake)));
        }
    }

    #[test]
    fn server_objects_require_the_production_fabric_surface() {
        let mut facts = Facts::default();
        let root = super::super::LEVEL_RESOURCE;
        for class in [
            root,
            super::super::PLAY_LISTENER,
            super::super::OPS,
            super::super::SCOREBOARD,
            super::super::ABILITIES,
        ] {
            facts.insert_class(class, Shim::default());
        }
        facts.set_full_surface_digest(
            "c7d02f8d9c00c8cf17c54e7efd5bc67dc18f331bb140c76a0ae6fe20b8ec44cd",
        );
        assert!(!audited_object_classes(&facts).contains(&root));
        let mut state = State::new(StdHost::with_counted_history(), facts);
        state.start_server(false).unwrap();
        for (kind, key) in [
            (HostKind::GameValue, "level-resource/."),
            (HostKind::GameSingleton, "game/server-owned/ops"),
            (HostKind::GameSingleton, "game/server-owned/scoreboard"),
            (
                HostKind::GameSingleton,
                "game/server-owned/play/0000000000000000000000000000002a/1",
            ),
            (
                HostKind::GameSingleton,
                "game/server-owned/abilities/0000000000000000000000000000002a/1.0",
            ),
        ] {
            let h = HostRef::new(kind, key);
            assert!(state.exact_game_class(&h).is_none());
        }
    }

    #[test]
    #[ignore = "requires pinned Fabric DECAF_MODMETA_SHIMS and DECAF_SCAN_LIBS_CP"]
    fn verified_block_graph_matches_live_shim_reads() {
        use horizon_native_java::hotspot_api::blocks::{DEFINITION, STATE};
        let dir = PathBuf::from(std::env::var_os("DECAF_MODMETA_SHIMS").unwrap());
        let Some((vm, out)) =
            bridge_fixture_with_shims("verified_block_graph_matches_live_shim_reads", Some(&dir))
        else {
            return;
        };
        let mut attachment = vm.attach().unwrap();
        // SAFETY: every local reference remains inside this attachment.
        let mut env = unsafe { attachment.raw_env() };
        crate::sandbox::register(&mut env).unwrap();
        super::super::scope(&mut env, |env| {
            let facts = Facts::read(dir.join("facts.txt").to_str().unwrap())?;
            let mut host = StdHost::with_counted_history();
            let sample = "fixture/blocks/VerifiedBlock";
            let inputs = "fixture/blocks/VerifiedBlock$Inputs";
            let impure = "fixture/blocks/VerifiedBlock$Impure";
            let chest = "fixture/blocks/VerifiedBlock$Chest";
            let holder = "fixture/blocks/VerifiedBlock$Holder";
            let shared = "fixture/blocks/VerifiedBlock$Shared";
            let faces = "fixture/blocks/VerifiedBlock$Faces";
            let classes = [sample, impure, inputs, chest, holder, shared, faces].map(|name| {
                horizon_native_java::ClassFile::parse(
                    &std::fs::read(out.join(format!("{name}.class"))).unwrap(),
                )
                .unwrap()
            });
            host.link_classes("fixture", classes).unwrap();
            let _session = install(State::try_new(host, facts)?);
            let props = "net/minecraft/world/level/block/state/BlockBehaviour$Properties";
            let package = "net/minecraft/world/level/block/state/properties";
            let block_class = "net/minecraft/world/level/block/Block";
            let mut loaded = Vec::new();
            for (name, input, kind) in [
                ("HORIZONTAL_FACING", "facing", "EnumProperty"),
                ("LIT", "lit", "BooleanProperty"),
            ] {
                let desc = format!("L{package}/{kind};");
                let property = env
                    .call_static_method(
                        format!("{package}/BlockStateProperties"),
                        format!("$decaf$get${name}"),
                        format!("(){desc}"),
                        &[],
                    )
                    .and_then(|v| v.l())
                    .map_err(|_| crate::java_error(env))?;
                let field = env
                    .get_static_field_id(inputs, input, &desc)
                    .map_err(|_| crate::java_error(env))?;
                env.set_static_field(inputs, field, JValue::Object(&property))
                    .map_err(|_| crate::java_error(env))?;
                loaded.push(property);
            }
            let builder = env
                .call_static_method(props, "of", format!("()L{props};"), &[])
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            with(|state| {
                let value = state
                    .decode_value(env, &builder, &format!("L{props};"))
                    .unwrap();
                let host = state.backend.host();
                let key = host
                    .get_static(
                        &route(
                            "net/minecraft/core/registries/Registries",
                            "BLOCK",
                            "Lnet/minecraft/resources/ResourceKey;",
                            RouteKind::StaticField,
                        )
                        .member,
                    )
                    .unwrap();
                host.invoke_instance(
                    &route(
                        props,
                        "setId",
                        &format!("(Lnet/minecraft/resources/ResourceKey;)L{props};"),
                        RouteKind::Virtual,
                    )
                    .member,
                    &value,
                    &[key],
                )
                .unwrap();
            });
            let block = env
                .new_object(sample, format!("(L{props};)V"), &[JValue::Object(&builder)])
                .map_err(|_| crate::java_error(env))?;
            let def = env
                .call_static_method(
                    block_class,
                    "$decaf$get$stateDefinition",
                    format!("(L{block_class};)L{DEFINITION};"),
                    &[JValue::Object(&block)],
                )
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            let getter = env
                .call_method(
                    &block,
                    "getStateDefinition",
                    format!("()L{DEFINITION};"),
                    &[],
                )
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            assert!(env.is_same_object(&def, &getter).unwrap());
            let any = "()Lnet/minecraft/world/level/block/state/StateHolder;";
            let first = env
                .call_method(&def, "any", any, &[])
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            let initial = env
                .call_method(&block, "defaultBlockState", format!("()L{STATE};"), &[])
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            assert!(env.is_same_object(&first, &initial).unwrap());
            let set = format!("(L{package}/Property;Ljava/lang/Comparable;)Ljava/lang/Object;");
            let south = env
                .get_static_field(
                    "net/minecraft/core/Direction",
                    "SOUTH",
                    "Lnet/minecraft/core/Direction;",
                )
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            let changed = env
                .call_method(
                    &first,
                    "setValue",
                    &set,
                    &[JValue::Object(&loaded[0]), JValue::Object(&south)],
                )
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            assert!(!env.is_same_object(&changed, &first).unwrap());
            // A game enum property reads back the constant's own object.
            let facing = env
                .call_method(
                    &changed,
                    "getValue",
                    format!("(L{package}/Property;)Ljava/lang/Comparable;"),
                    &[JValue::Object(&loaded[0])],
                )
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            assert!(env.is_same_object(&facing, &south).unwrap());
            let off = env
                .get_static_field("java/lang/Boolean", "FALSE", "Ljava/lang/Boolean;")
                .unwrap()
                .l()
                .unwrap();
            let dark = env
                .call_method(
                    &changed,
                    "setValue",
                    &set,
                    &[JValue::Object(&loaded[1]), JValue::Object(&off)],
                )
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            assert!(!env.is_same_object(&changed, &dark).unwrap());
            env.call_method(
                &block,
                "registerDefaultState",
                format!("(L{STATE};)V"),
                &[JValue::Object(&dark)],
            )
            .map_err(|_| crate::java_error(env))?;
            let default = env
                .call_method(&block, "defaultBlockState", format!("()L{STATE};"), &[])
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            assert!(env.is_same_object(&dark, &default).unwrap());
            let again = env
                .call_method(&def, "any", any, &[])
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            assert!(env.is_same_object(&again, &first).unwrap());
            let owner = env
                .call_method(&again, "getBlock", format!("()L{block_class};"), &[])
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            assert!(env.is_same_object(&block, &owner).unwrap());
            let held = env
                .get_field(&block, "stateDefinition", format!("L{DEFINITION};"))
                .unwrap()
                .l()
                .unwrap();
            assert!(env.is_same_object(&held, &def).unwrap());
            let states = env
                .get_field(&def, "states", "Lcom/google/common/collect/ImmutableList;")
                .unwrap()
                .l()
                .unwrap();
            assert_eq!(
                env.call_method(&states, "size", "()I", &[])
                    .unwrap()
                    .i()
                    .unwrap(),
                8
            );
            // The exact call answers that field's list, once per call.
            let calls = with(|state| state.backend.host_calls);
            for _ in 0..2 {
                let possible = env
                    .call_method(
                        &def,
                        "getPossibleStates",
                        "()Lcom/google/common/collect/ImmutableList;",
                        &[],
                    )
                    .and_then(|v| v.l())
                    .map_err(|_| crate::java_error(env))?;
                assert!(env.is_same_object(&possible, &states).unwrap());
            }
            assert_eq!(with(|state| state.backend.host_calls), calls + 2);
            // StateHolder keeps Object.hashCode. Below: no pin and no count.
            for state in [&dark, &first] {
                let hash = env
                    .call_method(state, "hashCode", "()I", &[])
                    .and_then(|v| v.i())
                    .map_err(|_| crate::java_error(env))?;
                let identity = env
                    .call_static_method(
                        "java/lang/System",
                        "identityHashCode",
                        "(Ljava/lang/Object;)I",
                        &[JValue::Object(state)],
                    )
                    .and_then(|v| v.i())
                    .map_err(|_| crate::java_error(env))?;
                assert_eq!(hash, identity);
            }
            assert_eq!(with(|state| state.backend.host_calls), calls + 4);
            with(|state| {
                let value = state
                    .decode_value(env, &dark, &format!("L{STATE};"))
                    .unwrap();
                assert!(
                    !state
                        .session_pins
                        .contains_key(&state.handles.id(&value).unwrap())
                );
                let Value::Host(h) = value else {
                    panic!("typed state")
                };
                let fake = Value::Host(HostRef::new(h.kind(), h.key()));
                assert!(matches!(
                    state.encode_value(env, fake, &format!("L{STATE};")),
                    Err(Fail::Refuse(_))
                ));
                assert_eq!(state.backend.host().unknown_host_call_count(), 0);
            });
            failed_eager_graphs_leave_no_handle(env, sample, &builder)?;
            let fake = env
                .new_string("enum/net/minecraft/core/Direction/SOUTH")
                .unwrap();
            assert!(
                env.call_method(
                    &first,
                    "setValue",
                    &set,
                    &[JValue::Object(&loaded[0]), JValue::Object(&fake)]
                )
                .is_err()
            );
            env.exception_clear().unwrap();
            assert_eq!(
                with(|state| state.backend.host().unknown_host_call_count()),
                1
            );
            let unsupported = env
                .new_object(impure, format!("(L{props};)V"), &[JValue::Object(&builder)])
                .map_err(|_| crate::java_error(env))?;
            let _ = env.call_static_method(
                block_class,
                "$decaf$get$stateDefinition",
                format!("(L{block_class};)L{DEFINITION};"),
                &[JValue::Object(&unsupported)],
            );
            if env.exception_check().unwrap() {
                env.exception_clear().unwrap()
            }
            assert_eq!(
                with(|state| state.backend.host().unknown_host_call_count()),
                2
            );
            let chest_object = env
                .new_object(chest, format!("(L{props};)V"), &[JValue::Object(&builder)])
                .map_err(|_| crate::java_error(env))?;
            assert_eq!(
                with(|state| state.backend.host().unknown_host_call_count()),
                3
            );
            let chest_default = env
                .call_method(
                    &chest_object,
                    "defaultBlockState",
                    format!("()L{STATE};"),
                    &[],
                )
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            // Unsupported cross-owner writes must not reach the textual
            // fallback, which would mutate the donor's default.
            for count in 4..=5 {
                assert!(
                    env.call_method(
                        &chest_object,
                        "registerDefaultState",
                        format!("(L{STATE};)V"),
                        &[JValue::Object(&first)],
                    )
                    .is_err()
                );
                env.exception_clear().unwrap();
                // The donor keeps its default. The receiver's real default is
                // now whatever the counted write stored (real Java's
                // registerDefaultState stores without checking): no answer.
                let current = env
                    .call_method(&block, "defaultBlockState", format!("()L{STATE};"), &[])
                    .and_then(|v| v.l())
                    .map_err(|_| crate::java_error(env))?;
                assert!(env.is_same_object(&current, &dark).unwrap());
                assert_eq!(
                    with(|state| state.backend.host().unknown_host_call_count()),
                    count
                );
            }
            assert_eq!(
                env.get_static_field(chest, "calls", "I")
                    .unwrap()
                    .i()
                    .unwrap(),
                0
            );
            // StateHolder.valueIndex compares property identity. Missing
            // trySetValue returns this. Missing setValue remains counted.
            let absent = env
                .call_static_method(
                    format!("{package}/BlockStateProperties"),
                    "$decaf$get$POWERED",
                    format!("()L{package}/BooleanProperty;"),
                    &[],
                )
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            for (p, want) in [(&loaded[1], true), (&absent, false)] {
                let present = env
                    .call_method(
                        &first,
                        "hasProperty",
                        format!("(L{package}/Property;)Z"),
                        &[JValue::Object(p)],
                    )
                    .and_then(|v| v.z())
                    .map_err(|_| crate::java_error(env));
                assert_eq!(present, Ok(want));
            }
            let operands = [JValue::Object(&absent), JValue::Object(&off)];
            let same = env
                .call_method(&first, "trySetValue", &set, &operands)
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env));
            assert!(
                same.is_ok(),
                "missing property must preserve receiver: {same:?}"
            );
            assert!(env.is_same_object(&first, &same?).unwrap());
            assert_eq!(with(|s| s.backend.host().unknown_host_call_count()), 5);
            assert!(
                env.call_method(&first, "setValue", &set, &operands)
                    .is_err()
            );
            env.exception_clear().unwrap();
            assert_eq!(with(|s| s.backend.host().unknown_host_call_count()), 6);
            // A property on a holder class nothing has initialized: the real
            // game would initialize it at Block.<init> 29, so the definition
            // stays unknown: the construction counts and the getter answers
            // with that call's placeholder.
            fn read_definition<'l>(env: &mut JNIEnv<'l>, block: &JObject) -> Option<JObject<'l>> {
                let block_class = "net/minecraft/world/level/block/Block";
                let def = env
                    .call_static_method(
                        block_class,
                        "$decaf$get$stateDefinition",
                        format!("(L{block_class};)L{DEFINITION};"),
                        &[JValue::Object(block)],
                    )
                    .and_then(|v| v.l());
                if env.exception_check().unwrap() {
                    env.exception_clear().unwrap();
                }
                def.ok().filter(|d| !d.is_null())
            }
            let early = env
                .new_object(shared, format!("(L{props};)V"), &[JValue::Object(&builder)])
                .map_err(|_| crate::java_error(env))?;
            let unknown = read_definition(env, &early).expect("counted definition read");
            assert!(is_placeholder(env, &unknown));
            assert_eq!(with(|s| s.backend.host().unknown_host_call_count()), 7);
            // Once the holder is initialized, its final field is the value the
            // mod's createBlockStateDefinition reads.
            let held = env
                .get_static_field(holder, "LIT", format!("L{package}/BooleanProperty;"))
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            assert!(env.is_same_object(&held, &loaded[1]).unwrap());
            let late = env
                .new_object(shared, format!("(L{props};)V"), &[JValue::Object(&builder)])
                .map_err(|_| crate::java_error(env))?;
            let def = read_definition(env, &late).expect("holder-backed definition");
            assert!(!is_placeholder(env, &def));
            let states = env
                .get_field(&def, "states", "Lcom/google/common/collect/ImmutableList;")
                .unwrap()
                .l()
                .unwrap();
            assert_eq!(
                env.call_method(&states, "size", "()I", &[])
                    .unwrap()
                    .i()
                    .unwrap(),
                2
            );
            assert_eq!(with(|s| s.backend.host().unknown_host_call_count()), 7);
            // The chest answered its default before the cross-owner writes
            // and counts it after them.
            assert!(!chest_default.is_null());
            assert!(
                env.call_method(
                    &chest_object,
                    "defaultBlockState",
                    format!("()L{STATE};"),
                    &[]
                )
                .is_err()
            );
            env.exception_clear().unwrap();
            assert_eq!(with(|s| s.backend.host().unknown_host_call_count()), 8);
            // `new Block(properties)` has one state, which is its default.
            // StairBlock's constructor is counted, but takes that live state.
            let plain = env
                .new_object(
                    block_class,
                    format!("(L{props};)V"),
                    &[JValue::Object(&builder)],
                )
                .map_err(|_| crate::java_error(env))?;
            let only = env
                .call_method(&plain, "defaultBlockState", format!("()L{STATE};"), &[])
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            assert!(!is_placeholder(env, &only));
            let def = read_definition(env, &plain).expect("a plain block's definition");
            let first = env
                .call_method(&def, "any", any, &[])
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            assert!(env.is_same_object(&only, &first).unwrap());
            let owner = env
                .call_method(&only, "getBlock", format!("()L{block_class};"), &[])
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            assert!(env.is_same_object(&plain, &owner).unwrap());
            assert_eq!(with(|s| s.backend.host().unknown_host_call_count()), 8);
            env.new_object(
                "net/minecraft/world/level/block/StairBlock",
                format!("(L{STATE};L{props};)V"),
                &[JValue::Object(&only), JValue::Object(&builder)],
            )
            .map_err(|_| crate::java_error(env))?;
            assert_eq!(with(|s| s.backend.host().unknown_host_call_count()), 9);
            // MultifaceSpreadeableBlock's constructor is counted, once. The default it
            // registers is known: dry, and already the state `setValue` would answer.
            let star = env
                .new_object(faces, format!("(L{props};)V"), &[JValue::Object(&builder)])
                .map_err(|_| crate::java_error(env))?;
            assert_eq!(with(|s| s.backend.host().unknown_host_call_count()), 10);
            let dry = env
                .call_method(&star, "defaultBlockState", format!("()L{STATE};"), &[])
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            assert!(!is_placeholder(env, &dry));
            let water = env
                .call_static_method(
                    "net/minecraft/world/level/block/MultifaceBlock",
                    "$decaf$get$WATERLOGGED",
                    format!("()L{package}/BooleanProperty;"),
                    &[],
                )
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            let same = env
                .call_method(
                    &dry,
                    "setValue",
                    &set,
                    &[JValue::Object(&water), JValue::Object(&off)],
                )
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            assert!(env.is_same_object(&dry, &same).unwrap());
            env.call_method(
                &star,
                "registerDefaultState",
                format!("(L{STATE};)V"),
                &[JValue::Object(&same)],
            )
            .map_err(|_| crate::java_error(env))?;
            let def = read_definition(env, &star).expect("the inherited definition");
            let wet = env
                .call_method(&def, "any", any, &[])
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            assert!(!env.is_same_object(&dry, &wet).unwrap());
            assert_eq!(with(|s| s.backend.host().unknown_host_call_count()), 10);
            Ok(())
        })
        .unwrap();
        attachment.detach().unwrap();
        // SAFETY: the session has closed and the owner detached.
        unsafe { vm.destroy() }.unwrap();
        std::fs::remove_dir_all(out).unwrap();
    }

    #[test]
    fn typed_registration_needs_real_facts() {
        let commands = "net/minecraft/commands/Commands";
        let owner = "net/minecraft/server/permissions/PermissionProviderCheck";
        let check = "Lnet/minecraft/server/permissions/PermissionCheck;";
        let field = route(commands, "LEVEL_ADMINS", check, RouteKind::StaticField);
        let factory = route(
            commands,
            "hasPermission",
            &format!("({check})L{owner};"),
            RouteKind::Static,
        );
        let mut facts = Facts::default();
        // A class name, non-adapter bit and even a copied header are insufficient.
        facts.insert_class(owner, Shim::default());
        facts.set_full_surface_digest(
            "c7d02f8d9c00c8cf17c54e7efd5bc67dc18f331bb140c76a0ae6fe20b8ec44cd",
        );
        assert!(!audited_object_classes(&facts).contains(&owner));
        let mut s = State::new(StdHost::with_counted_history(), facts);
        let input = s.backend.host().get_static(&field.member).unwrap();
        let calls = s.backend.host_calls;
        let unknown = s.unknown_count();
        let id = s.routes.link(factory).unwrap();
        let r = Arc::clone(s.routes.get(id).unwrap());
        s.ensure_models_bound().unwrap();
        assert!(matches!(
            s.backend.dispatch(&r, None, &[input], &[]),
            Err(Fail::Counted)
        ));
        assert_eq!(s.unknown_count(), unknown + 1);
        assert_eq!(s.backend.host_calls, calls + 1);
    }

    #[test]
    #[ignore = "requires pinned Fabric DECAF_MODMETA_SHIMS and DECAF_SCAN_LIBS_CP"]
    fn typed_registration_boxed_shape() {
        let dir = PathBuf::from(std::env::var_os("DECAF_MODMETA_SHIMS").unwrap());
        let Some((vm, out)) =
            bridge_fixture_with_shims("typed_registration_boxed_shape", Some(&dir))
        else {
            return;
        };
        let mut attachment = vm.attach().unwrap();
        // SAFETY: all JNI references stay within this attachment.
        let mut env = unsafe { attachment.raw_env() };
        crate::sandbox::register(&mut env).unwrap();
        super::super::scope(&mut env, |env| {
            let facts = Facts::read(dir.join("facts.txt").to_str().unwrap())?;
            let _session = install(State::try_new(StdHost::with_counted_history(), facts)?);
            let owner = "net/minecraft/commands/Commands";
            let field = "Lnet/minecraft/server/permissions/PermissionCheck;";
            let desc =
                format!("({field})Lnet/minecraft/server/permissions/PermissionProviderCheck;");
            let id = with(|s| s.routes.declared(owner, "hasPermission", &desc).unwrap());
            let gm = env
                .call_static_method(
                    owner,
                    "$decaf$get$LEVEL_GAMEMASTERS",
                    format!("(){field}"),
                    &[],
                )
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            let null = JObject::null();
            let recv = env.new_object("java/lang/Object", "()V", &[]).unwrap();
            let empty = env.new_object_array(0, "java/lang/Object", &null).unwrap();
            let one = env.new_object_array(1, "java/lang/Object", &gm).unwrap();
            let two = env.new_object_array(2, "java/lang/Object", &null).unwrap();
            env.set_object_array_element(&two, 0, &gm).unwrap();
            let counts = || with(|s| (s.backend.host_calls, s.unknown_count(), s.refusals.len()));
            let (calls, unknown, refused) = counts();
            let arity = "command permission factory expects one argument";
            for (i, (receiver, args, message)) in [
                (&recv, &*one, "static route has a receiver"),
                (&null, &*two, arity),
                (&null, &*empty, arity),
                (&null, &null, arity),
            ]
            .into_iter()
            .enumerate()
            {
                let answer = env.call_static_method(
                    "decaf/rt/Bridge",
                    "call",
                    "(ILjava/lang/Object;[Ljava/lang/Object;)Ljava/lang/Object;",
                    &[
                        JValue::Int(id),
                        JValue::Object(receiver),
                        JValue::Object(args),
                    ],
                );
                assert!(answer.is_err(), "malformed call {i} returned a result");
                let reason = crate::java_error(env);
                assert!(
                    reason.contains("decaf.rt.Refused") && reason.contains(message),
                    "{i}: {reason}"
                );
                assert_eq!(counts(), (calls, unknown, refused + i + 1), "{i}: {reason}");
            }
            // A valid call after the refusals still answers, and is counted once.
            let valid = env
                .call_static_method(owner, "hasPermission", &desc, &[JValue::Object(&gm)])
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            assert!(super::super::linked_value(env, &valid)?.is_some());
            assert_eq!(counts(), (calls + 1, unknown, refused + 4));
            Ok(())
        })
        .unwrap();
        attachment.detach().unwrap();
        // SAFETY: the only attachment has been detached.
        unsafe { vm.destroy() }.unwrap();
        std::fs::remove_dir_all(out).unwrap();
    }

    #[test]
    #[ignore = "requires pinned Fabric DECAF_MODMETA_SHIMS and DECAF_SCAN_LIBS_CP"]
    fn typed_registration() {
        use crate::embed::commands;
        use horizon_native_java::brigadier::Requirement;
        let dir = PathBuf::from(std::env::var_os("DECAF_MODMETA_SHIMS").unwrap());
        let Some((vm, out)) = bridge_fixture_with_shims("typed_registration", Some(&dir)) else {
            return;
        };
        let mut attachment = vm.attach().unwrap();
        // SAFETY: all JNI references stay within this attachment.
        let mut env = unsafe { attachment.raw_env() };
        crate::sandbox::register(&mut env).unwrap();
        let fixture = "fixture/TypedRegistration";
        let owner = "net/minecraft/server/permissions/PermissionProviderCheck";
        let check = "Lnet/minecraft/server/permissions/PermissionCheck;";
        let mut previous = None;
        for _ in 0..2 {
            super::super::scope(&mut env, |env| {
                let facts = Facts::read(dir.join("facts.txt").to_str().unwrap())?;
                assert!(audited_object_classes(&facts).contains(&owner));
                let _session = install(State::try_new(StdHost::with_counted_history(), facts)?);
                let mut checks = Vec::new();
                for name in ["GAMEMASTERS", "ADMINS", "OWNERS", "ALL", "MODERATORS"] {
                    checks.push(env.call_static_method("net/minecraft/commands/Commands",
                        format!("$decaf$get$LEVEL_{name}"), format!("(){check}"), &[])
                        .and_then(|v| v.l()).map_err(|_| crate::java_error(env))?);
                }
                let dispatcher = commands::dispatcher(env)?;
                let predicate = env.call_static_method(fixture, "register",
                    format!("(Lcom/mojang/brigadier/CommandDispatcher;{check}{check}{check})L{owner};"),
                    &[JValue::Object(dispatcher.as_obj()), JValue::Object(&checks[0]),
                    JValue::Object(&checks[1]), JValue::Object(&checks[2])])
                    .and_then(|v| v.l()).map_err(|_| crate::java_error(env))?;
                let value = super::super::linked_value(env, &predicate)?.unwrap();
                let Value::Host(handle) = &value else { panic!("unlinked predicate"); };
                let forged = Value::Host(HostRef::new(handle.kind(), handle.key()));
                assert!(super::super::java_for_or_why(env, forged, "Ljava/lang/Object;").is_err());
                let alias = super::super::java_for_or_why(env, value.clone(), "Ljava/util/function/Predicate;")?;
                assert!(env.is_same_object(&predicate, &alias).unwrap());
                with(|s| {
                    assert!(!s.session_pins.contains_key(&s.handles.id(&value).unwrap()));
                    assert_eq!(s.unknown_count() + s.refusals.len(), 0);
                });
                let read = commands::walk(env, true)?.into_read();
                assert_eq!(read.gaps.values().sum::<usize>(), 4, "{:?}", read.gaps);
                assert_eq!(read.tree.nodes.len(), 10);
                for (literal, level) in [("contracttwo",2), ("contractagain",2), ("admin",3), ("contractfour",4), ("gm",2)] {
                    let node = read.tree.nodes.iter().find(|n| n.kind.name() == literal).unwrap();
                    assert_eq!(node.requirement, Some(Requirement::Level(level)));
                    assert!(node.command.is_some());
                }
                assert_eq!(read.tree.nodes.iter().filter(|n|
                    matches!(n.requirement, Some(Requirement::Predicate(_)))).count(), 4);
                let count = || with(|s| s.unknown_count() + s.refusals.len());
                for probe in 1..=15 {
                    let before = count();
                    let calls = with(|s| s.backend.host_calls);
                    let input = match probe { 14 => 3, 15 => 4, _ => 0 };
                    assert!(env.call_static_method(fixture, "unsupported", format!("(L{owner};{check}I)V"),
                        &[JValue::Object(&predicate), JValue::Object(&checks[input]),
                          JValue::Int(if probe >= 14 { 0 } else { probe })]).is_err());
                    let reason = crate::java_error(env);
                    assert!(reason.contains("decaf.rt.Refused"), "{probe}: {reason}");
                    assert_eq!(count(), before + 1, "{probe}: {reason}");
                    // Null check, record accessor, typed and erased test, hash and unsupported levels.
                    if matches!(probe, 2..=4 | 9 | 11 | 14 | 15) {
                        assert_eq!(with(|s| s.backend.host_calls), calls + 1, "{probe}: {reason}");
                    }
                }
                // Exercise the primitive lane directly too. No Java source or
                // permission lookup is involved, even for the typed overload.
                with(|s| {
                    let recv = s.handles.id(&value).unwrap();
                    for (name, desc) in [("test", "(Ljava/lang/Object;)Z"),
                        ("test", "(Lnet/minecraft/server/permissions/PermissionSetSupplier;)Z"),
                        ("equals", "(Ljava/lang/Object;)Z"), ("hashCode", "()I")] {
                        let id = s.routes.link(RouteSpec {kind: RouteKind::Virtual,
                            member: MethodRef {owner: owner.into(), name: name.into(), descriptor: desc.into()}}).unwrap();
                        let before = s.unknown_count();
                        let calls = s.backend.host_calls;
                        let result = if name == "hashCode" {
                            lanes::invoke(s, None, id, recv, [])
                        } else { lanes::invoke(s, None, id, recv, [0]) };
                        assert!(matches!(result, Err(Fail::Counted)), "{result:?}");
                        assert_eq!(s.unknown_count(), before + 1);
                        assert_eq!(s.backend.host_calls, calls + 1);
                    }
                });
                with(|s| {
                    let field = route(owner, "test", check, RouteKind::InstanceField);
                    let id = s.routes.link(field).unwrap();
                    let r = Arc::clone(s.routes.get(id).unwrap());
                    s.ensure_models_bound().unwrap();
                    let before = s.unknown_count();
                    assert!(matches!(s.backend.dispatch(&r, Some(&value), &[], &[]), Err(Fail::Counted)));
                    assert_eq!(s.unknown_count(), before + 1);
                });
                if let Some((old, old_value)) = previous.take() {
                    assert!(super::super::java_for_or_why(env, old_value, "Ljava/lang/Object;").is_err());
                    assert!(env.call_method(&old, "hashCode", "()I", &[]).is_err());
                    assert!(crate::java_error(env).contains("stale cross-session"));
                }
                previous = Some((alias, value));
                commands::forget(env);
                Ok(())
            }).unwrap();
        }
        drop(previous);
        attachment.detach().unwrap();
        // SAFETY: the last scope joined its reaper and the owner detached.
        unsafe { vm.destroy() }.unwrap();
        std::fs::remove_dir_all(out).unwrap();
    }

    /// Architectury's `registry.keySet().contains(id)`: true for an id a mod registered, refused
    /// for everything else, and never false.
    #[test]
    #[ignore = "requires pinned Fabric DECAF_MODMETA_SHIMS and DECAF_SCAN_LIBS_CP"]
    fn registry_keys_answer_only_a_registered_id() {
        const PROBE: &str = "fixture/registry/RegistryKeysProbe";
        const OBJECT: &str = "Ljava/lang/Object;";
        const READ: &str = "net/minecraft/core/MappedRegistry#keySet()Ljava/util/Set;";
        let dir = PathBuf::from(std::env::var_os("DECAF_MODMETA_SHIMS").unwrap());
        let Some((vm, out)) =
            bridge_fixture_with_shims("registry_keys_answer_only_a_registered_id", Some(&dir))
        else {
            return;
        };
        let mut attachment = vm.attach().unwrap();
        // SAFETY: every local reference remains inside this attachment.
        let mut env = unsafe { attachment.raw_env() };
        crate::sandbox::register(&mut env).unwrap();
        super::super::scope(&mut env, |env| {
            let facts = Facts::read(dir.join("facts.txt").to_str().unwrap())?;
            let mut host = StdHost::with_counted_history();
            let thing = std::fs::read(out.join(format!("{PROBE}$Thing.class"))).unwrap();
            host.link_classes(
                "fixture",
                [horizon_native_java::ClassFile::parse(&thing).unwrap()],
            )
            .unwrap();
            let _session = install(State::try_new(host, facts)?);
            with(|state| state.open_entity_types_for_test());

            // `name(text)`, for the probe's methods that take one string.
            fn named<'l>(
                env: &mut JNIEnv<'l>,
                name: &str,
                text: &str,
            ) -> Result<JObject<'l>, String> {
                let text = env.new_string(text).unwrap();
                env.call_static_method(
                    PROBE,
                    name,
                    "(Ljava/lang/String;)Ljava/lang/Object;",
                    &[JValue::Object(&text)],
                )
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))
            }
            fn register(env: &mut JNIEnv, text: &str, thing: &JObject) -> Result<(), String> {
                let text = env.new_string(text).unwrap();
                env.call_static_method(
                    PROBE,
                    "register",
                    format!("(Ljava/lang/String;{OBJECT})V"),
                    &[JValue::Object(&text), JValue::Object(thing)],
                )
                .map(|_| ())
                .map_err(|_| crate::java_error(env))
            }
            fn keys<'l>(env: &mut JNIEnv<'l>, registry: &JObject) -> Result<JObject<'l>, String> {
                env.call_static_method(
                    PROBE,
                    "keys",
                    format!("({OBJECT}){OBJECT}"),
                    &[JValue::Object(registry)],
                )
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))
            }
            fn contains(env: &mut JNIEnv, keys: &JObject, key: &JObject) -> Result<bool, String> {
                env.call_static_method(
                    PROBE,
                    "contains",
                    format!("({OBJECT}{OBJECT})Z"),
                    &[JValue::Object(keys), JValue::Object(key)],
                )
                .and_then(|v| v.z())
                .map_err(|_| crate::java_error(env))
            }
            let reads = || {
                with(|state| {
                    state
                        .backend
                        .host()
                        .unknown_host_calls()
                        .into_iter()
                        .find(|(name, _)| name == READ)
                        .map_or(0, |(_, count)| count)
                })
            };
            let total = || with(|state| state.backend.host().unknown_host_call_count());
            // Refused, naming the counted read, with nothing more counted.
            let refused = |env: &mut JNIEnv, keys: &JObject, key: &JObject, what: &str| {
                let before = total();
                let refusal = contains(env, keys, key).expect_err(what);
                assert!(
                    refusal.contains(READ) && refusal.contains("java/util/Set#contains"),
                    "{what}: {refusal}"
                );
                assert_eq!(total(), before, "{what}");
            };

            let items = named(env, "registry", "ITEM")?;
            let brush = named(env, "thing", "demo:brush")?;
            let id = named(env, "id", "demo:brush")?;
            // The set is a live view: one read before the registration sees the id after it.
            let early = keys(env, &items)?;
            assert!(is_placeholder(env, &early));
            assert_eq!(reads(), 1);
            refused(env, &early, &id, "not registered yet");
            register(env, "demo:brush", &brush)?;
            let read = keys(env, &items)?;
            assert_eq!(reads(), 2, "each read stays counted");
            for keys in [&early, &read] {
                let before = total();
                assert!(contains(env, keys, &id)?);
                assert_eq!(total(), before);
            }
            // An equal identifier made apart, and the entry itself.
            let equal = named(env, "id", "demo:brush")?;
            assert!(contains(env, &read, &equal)?);
            let value = named(env, "value", "demo:brush")?;
            assert!(env.is_same_object(&value, &brush).unwrap());

            // No other id is called absent, vanilla's own included.
            for text in ["demo:other", "minecraft:stone"] {
                let other = named(env, "id", text)?;
                refused(env, &read, &other, text);
            }
            refused(env, &read, &JObject::null(), "null");
            refused(env, &read, &items, "not an identifier");
            let text: JObject = env.new_string("demo:brush").unwrap().into();
            refused(env, &read, &text, "the id's text");
            let blocks = named(env, "registry", "BLOCK")?;
            let blocks = keys(env, &blocks)?;
            refused(env, &blocks, &id, "another registry");
            // A counted operand names its own producer.
            let refusal = contains(env, &read, &blocks).unwrap_err();
            assert!(refusal.contains(READ), "{refusal}");

            // The game throws for the second id of one object, so neither is known.
            let twice = named(env, "thing", "demo:twice")?;
            register(env, "demo:twice", &twice)?;
            let twice_id = named(env, "id", "demo:twice")?;
            assert!(contains(env, &read, &twice_id)?);
            register(env, "demo:again", &twice)?;
            let again = named(env, "id", "demo:again")?;
            refused(env, &read, &twice_id, "one object, first id");
            refused(env, &read, &again, "one object, second id");
            assert!(contains(env, &read, &id)?);

            for what in [
                "size",
                "isEmpty",
                "iterator",
                "spliterator",
                "stream",
                "parallelStream",
                "forEach",
                "toArray",
                "toArray typed",
                "toArray generator",
                "containsAll",
                "add",
                "addAll",
                "remove",
                "removeAll",
                "retainAll",
                "removeIf",
                "clear",
                "equals",
                "hashCode",
                "toString",
                "copy",
            ] {
                let before = total();
                let name = env.new_string(what).unwrap();
                let refusal = env
                    .call_static_method(
                        PROBE,
                        "use",
                        format!("({OBJECT}{OBJECT}Ljava/lang/String;)V"),
                        &[
                            JValue::Object(&read),
                            JValue::Object(&id),
                            JValue::Object(&name),
                        ],
                    )
                    .map(|_| ())
                    .map_err(|_| crate::java_error(env))
                    .expect_err(what);
                assert!(refusal.contains(READ), "{what}: {refusal}");
                assert_eq!(total(), before, "{what}");
            }
            // None of those changed the registry.
            assert!(contains(env, &read, &id)?);
            // Handed to the game it is the counted value, as before.
            let value = with(|state| state.decode_value(env, &read, "Ljava/util/Set;"))
                .map_err(|fail| format!("{fail:?}"))?;
            assert!(super::super::placeholder_call(&value).is_some_and(|call| call == READ));

            // Another session, a closed or unknown phase, and Mixins that are not known.
            let session = with(|state| state.session_id as i64);
            for (session, present) in [(session, true), (session + 1, false), (0, false)] {
                let answer = env
                    .call_static_method(
                        "decaf/rt/Bridge",
                        "registryKeyPresent",
                        format!("(J{OBJECT}{OBJECT})Z"),
                        &[
                            JValue::Long(session),
                            JValue::Object(&items),
                            JValue::Object(&id),
                        ],
                    )
                    .and_then(|v| v.z())
                    .map_err(|_| crate::java_error(env))?;
                assert_eq!(answer, present, "{session}");
            }
            for stage in [None, Some("preLaunch")] {
                with(|state| state.set_entity_type_phase(stage));
                refused(env, &read, &id, "phase");
            }
            with(|state| {
                state.set_entity_type_phase(Some("main"));
                state.install_delayed_freeze(false);
            });
            refused(env, &read, &id, "no proven delayed freeze");
            with(|state| state.open_entity_types_for_test());
            assert!(contains(env, &read, &id)?);
            let mixins = |mixins| with(|state| state.backend.host().install_game_mixins(mixins));
            mixins(horizon_native_java::GameMixins::Pending);
            refused(env, &read, &id, "pending Mixins");
            mixins(horizon_native_java::GameMixins::Absent);
            assert!(contains(env, &read, &id)?);

            // A use of what can take an id out ends the answers, for a set read earlier too.
            env.call_static_method("decaf/rt/Bridge", "exposeRegistryKeys", "()V", &[])
                .map_err(|_| crate::java_error(env))?;
            refused(env, &read, &id, "exposed");
            let late = keys(env, &items)?;
            refused(env, &late, &id, "exposed, read again");
            with(|state| state.backend.registry_keys_exposed = false);
            assert!(contains(env, &late, &id)?);
            let [owner, name, desc] = [
                "net/fabricmc/fabric/impl/registry/sync/RemappableRegistry",
                "unmap",
                "()V",
            ]
            .map(|text| env.new_string(text).unwrap());
            env.call_static_method(
                "decaf/rt/sandbox/Boundary",
                "countTrusted",
                "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)V",
                &[
                    JValue::Object(&owner),
                    JValue::Object(&name),
                    JValue::Object(&desc),
                ],
            )
            .map_err(|_| crate::java_error(env))?;
            refused(env, &late, &id, "a counted unmap");

            // The game after the freeze. Last, since nothing in a real session reopens it.
            with(|state| state.backend.registry_keys_exposed = false);
            assert!(contains(env, &late, &id)?);
            with(|state| state.freeze_entity_types());
            refused(env, &late, &id, "frozen");

            // A Mixin the JVM's own record names on one of the classes, without a proof.
            with(|state| state.open_entity_types_for_test());
            assert!(contains(env, &late, &id)?);
            let target = env
                .new_string("net/minecraft/core/DefaultedMappedRegistry")
                .unwrap();
            env.call_static_method(
                "decaf/rt/GameMixins",
                "markTargeted",
                "(Ljava/lang/String;)V",
                &[JValue::Object(&target)],
            )
            .map_err(|_| crate::java_error(env))?;
            refused(env, &late, &id, "an unread Mixin");
            Ok(())
        })
        .unwrap();
        attachment.detach().unwrap();
        // SAFETY: no active session or attached thread remains.
        unsafe { vm.destroy() }.unwrap();
        std::fs::remove_dir_all(out).unwrap();
    }

    /// Walks of the block registry, and `getOptional` of an id it lacks, over the pinned shims.
    #[test]
    #[ignore = "requires pinned Fabric DECAF_MODMETA_SHIMS and DECAF_SCAN_LIBS_CP"]
    fn block_registry_views_hold_every_block() {
        const PROBE: &str = "fixture/registry/RegistryViewsProbe";
        const OBJECT: &str = "Ljava/lang/Object;";
        let dir = PathBuf::from(std::env::var_os("DECAF_MODMETA_SHIMS").unwrap());
        let Some((vm, out)) =
            bridge_fixture_with_shims("block_registry_views_hold_every_block", Some(&dir))
        else {
            return;
        };
        let mut attachment = vm.attach().unwrap();
        // SAFETY: every local reference remains inside this attachment.
        let mut env = unsafe { attachment.raw_env() };
        crate::sandbox::register(&mut env).unwrap();
        super::super::scope(&mut env, |env| {
            let facts = Facts::read(dir.join("facts.txt").to_str().unwrap())?;
            let mut host = StdHost::with_counted_history();
            let lamp = std::fs::read(out.join(format!("{PROBE}$Lamp.class"))).unwrap();
            host.link_classes(
                "fixture",
                [horizon_native_java::ClassFile::parse(&lamp).unwrap()],
            )
            .unwrap();
            let _session = install(State::try_new(host, facts)?);
            with(|state| state.open_entity_types_for_test());

            /// `name(text)`, for the probe's methods that take one string.
            fn named<'l>(
                env: &mut JNIEnv<'l>,
                name: &str,
                result: &str,
                text: &str,
            ) -> Result<jni::objects::JValueOwned<'l>, String> {
                let text = env.new_string(text).unwrap();
                env.call_static_method(
                    PROBE,
                    name,
                    format!("(Ljava/lang/String;){result}"),
                    &[JValue::Object(&text)],
                )
                .map_err(|_| crate::java_error(env))
            }
            fn made<'l>(
                env: &mut JNIEnv<'l>,
                name: &str,
                text: &str,
            ) -> Result<JObject<'l>, String> {
                Ok(named(env, name, OBJECT, text)?.l().unwrap())
            }
            fn register(env: &mut JNIEnv, text: &str, block: &JObject) -> Result<(), String> {
                let text = env.new_string(text).unwrap();
                env.call_static_method(
                    PROBE,
                    "register",
                    format!("(Ljava/lang/String;{OBJECT})V"),
                    &[JValue::Object(&text), JValue::Object(block)],
                )
                .map(|_| ())
                .map_err(|_| crate::java_error(env))
            }
            /// Every view. A walk of the entries is noted, and the test goes on without it.
            fn walk(env: &mut JNIEnv, lamps: &[&JObject]) -> Result<(), String> {
                with(|state| state.trust_block_registry());
                let array = env
                    .new_object_array(lamps.len() as i32, "java/lang/Object", JObject::null())
                    .unwrap();
                for (index, lamp) in lamps.iter().enumerate() {
                    env.set_object_array_element(&array, index as i32, lamp)
                        .unwrap();
                }
                env.call_static_method(
                    PROBE,
                    "walk",
                    format!("([{OBJECT})V"),
                    &[JValue::Object(&array)],
                )
                .map_err(|_| crate::java_error(env))?;
                with(|state| {
                    let walks = super::super::registration_order::walks(state);
                    assert_eq!(walks.len(), 1, "{walks:?}");
                    assert!(walks[0].starts_with("entrySet of minecraft:block"));
                    state.registration_order.forget_walks();
                });
                Ok(())
            }
            fn using(env: &mut JNIEnv, view: &JObject) -> Result<(), String> {
                env.call_static_method(
                    PROBE,
                    "use",
                    format!("({OBJECT})V"),
                    &[JValue::Object(view)],
                )
                .map(|_| ())
                .map_err(|_| crate::java_error(env))
            }
            let total = || with(|state| state.backend.host().unknown_host_call_count());
            let views = ["iterator", "stream", "entrySet"];

            let first = made(env, "lamp", "demo:lamp")?;
            let second = made(env, "lamp", "demo:bench")?;
            // No prior failure is needed to make a missing id inconclusive.
            let before = total();
            let refusal = named(env, "absent", "V", "demo:lamp").expect_err("no registry proof");
            assert!(refusal.contains("getOptional"), "{refusal}");
            assert!(total() > before, "standing gap before registration");
            register(env, "demo:lamp", &first)?;
            // As in a launch, without the test's trust: nothing is walked, and no id is absent.
            for what in views {
                let before = total();
                let view = made(env, "view", what).unwrap();
                assert!(total() > before, "standing gap: {what}");
                assert!(using(env, &view).is_err(), "standing gap: {what}");
            }
            let before = total();
            assert!(named(env, "absent", "V", "demo:bench").is_err());
            assert!(total() > before, "standing gap: lookup");
            let before = total();
            walk(env, &[&first])?;
            named(env, "absent", "V", "demo:bench")?;
            named(env, "absent", "V", "minecraft:not_a_block")?;
            let found = made(env, "present", "demo:lamp")?;
            assert!(env.is_same_object(&found, &first).unwrap());
            assert_eq!(total(), before, "nothing was counted");

            // A view that was made before a write is over. The game's would show the new entry.
            let old = views.map(|what| made(env, "view", what).unwrap());
            register(env, "demo:bench", &second)?;
            for (view, what) in old.iter().zip(views) {
                let refusal = using(env, view).expect_err(what);
                assert!(
                    refusal.contains("written during a walk"),
                    "{what}: {refusal}"
                );
            }
            let before = total();
            walk(env, &[&first, &second])?;
            assert_eq!(total(), before);

            // Once a mod walks the entries, the order it saw is this launch's alone, and so is that
            // of what it registers next. Their number is the same in every launch.
            let entries = made(env, "view", "entrySet")?;
            let ordered = || with(|state| state.registry_order_known("minecraft:block"));
            assert_eq!(
                env.call_method(&entries, "size", "()I", &[])
                    .unwrap()
                    .i()
                    .unwrap(),
                1288
            );
            assert!(ordered());
            using(env, &entries)?;
            assert!(!ordered());
            let unordered = |env: &mut JNIEnv, why: &str| {
                for what in ["iterator", "stream"] {
                    let before = total();
                    let view = made(env, "view", what).unwrap();
                    assert!(total() > before, "{why}: {what}");
                    assert!(using(env, &view).is_err(), "{why}: {what}");
                    // That refusal alone ends the answers.
                    with(|state| state.trust_block_registry());
                }
                let before = total();
                let entries = made(env, "view", "entrySet").unwrap();
                using(env, &entries).unwrap();
                named(env, "absent", "V", "demo:none").unwrap();
                assert_eq!(total(), before, "{why}");
            };
            unordered(env, "after a walk of the entries");
            with(|state| state.registration_order.forget_walks());
            walk(env, &[&first, &second])?;

            // Each of these leaves the calls counted, and the ordinary placeholder refuses.
            let counted = |env: &mut JNIEnv, why: &str| {
                for what in views {
                    let before = total();
                    let view = made(env, "view", what).unwrap();
                    assert!(total() > before, "{why}: {what}");
                    assert!(using(env, &view).is_err(), "{why}: {what}");
                    if why != "a refusal" {
                        with(|state| state.trust_block_registry());
                    }
                }
                let before = total();
                assert!(named(env, "absent", "V", "demo:none").is_err(), "{why}");
                assert!(total() > before, "{why}");
            };
            with(|state| state.set_entity_type_phase(Some("preLaunch")));
            counted(env, "phase");
            with(|state| state.open_entity_types_for_test());
            let mixins = |mixins| with(|state| state.backend.host().install_game_mixins(mixins));
            mixins(horizon_native_java::GameMixins::Pending);
            counted(env, "pending Mixins");
            mixins(horizon_native_java::GameMixins::Absent);
            with(|state| state.backend.registry_keys_exposed = true);
            counted(env, "an entry may be gone");
            with(|state| state.backend.registry_keys_exposed = false);
            walk(env, &[&first, &second])?;

            // A row that was registered in a loop over a hash set.
            with(|state| {
                state.registration_order.mark(0..1, 0, "loop".into());
            });
            unordered(env, "a row with no known place");
            with(|state| state.registration_order = Default::default());
            walk(env, &[&first, &second])?;

            // An alias changes what a lookup finds, and no walk.
            with(|state| state.backend.registry_writes.alias_added());
            let before = total();
            assert!(named(env, "absent", "V", "demo:none").is_err());
            assert!(total() > before);
            walk(env, &[&first, &second])?;

            // The mod that was refused, or failed, may have had a block to register. A view that is
            // held by then is over too.
            let held = views.map(|what| made(env, "view", what).unwrap());
            with(|state| state.note_launch_failures(&["main demo.Mod: thrown".into()]));
            for (view, what) in held.iter().zip(views) {
                assert!(using(env, view).is_err(), "{what}");
            }
            counted(env, "a refusal");
            walk(env, &[&first, &second])?;

            // The game throws for a second id of one block, so what it holds is not known.
            register(env, "demo:again", &first)?;
            counted(env, "one block twice");
            Ok(())
        })
        .unwrap();
        attachment.detach().unwrap();
        // SAFETY: no active session or attached thread remains.
        unsafe { vm.destroy() }.unwrap();
        std::fs::remove_dir_all(out).unwrap();
    }

    /// `FabricParticleTypes.simple` makes and registers objects of Fabric's class on a server.
    #[test]
    #[ignore = "requires pinned Fabric DECAF_MODMETA_SHIMS and DECAF_SCAN_LIBS_CP"]
    fn fabrics_simple_particles_are_objects_of_its_class() {
        const PROBE: &str = "fixture/registry/FabricParticleProbe";
        let dir = PathBuf::from(std::env::var_os("DECAF_MODMETA_SHIMS").unwrap());
        let Some((vm, out)) = bridge_fixture_with_shims(
            "fabrics_simple_particles_are_objects_of_its_class",
            Some(&dir),
        ) else {
            return;
        };
        let mut attachment = vm.attach().unwrap();
        // SAFETY: every local reference remains inside this attachment.
        let mut env = unsafe { attachment.raw_env() };
        crate::sandbox::register(&mut env).unwrap();
        super::super::scope(&mut env, |env| {
            let facts = Facts::read(dir.join("facts.txt").to_str().unwrap())?;
            let host = StdHost::with_counted_history().with_environment_type("SERVER");
            let _session = install(State::try_new(host, facts)?);
            let total = || with(|state| state.backend.host().unknown_host_call_count());
            let before = total();
            env.call_static_method(PROBE, "made", "()V", &[])
                .map_err(|_| crate::java_error(env))?;
            assert_eq!(total(), before, "nothing was counted");

            // A Mixin selection that is not read yet may hold one on the constructor.
            with(|state| {
                let mixins = horizon_native_java::GameMixins::Pending;
                state.backend.host().install_game_mixins(mixins);
            });
            let _ = env
                .call_static_method(PROBE, "one", "()Ljava/lang/Object;", &[])
                .map_err(|_| crate::java_error(env));
            assert!(total() > before, "pending Mixins");
            Ok(())
        })
        .unwrap();
        attachment.detach().unwrap();
        // SAFETY: no active session or attached thread remains.
        unsafe { vm.destroy() }.unwrap();
        std::fs::remove_dir_all(out).unwrap();
    }

    /// `ItemStack.EMPTY` is one Java object, and no other empty stack crosses as it.
    #[test]
    #[ignore = "requires pinned Fabric DECAF_MODMETA_SHIMS and DECAF_SCAN_LIBS_CP"]
    fn the_empty_stack_field_is_one_object() {
        const PROBE: &str = "fixture/registry/EmptyStackProbe";
        const STACK: &str = "Lnet/minecraft/world/item/ItemStack;";
        let dir = PathBuf::from(std::env::var_os("DECAF_MODMETA_SHIMS").unwrap());
        let Some((vm, out)) =
            bridge_fixture_with_shims("the_empty_stack_field_is_one_object", Some(&dir))
        else {
            return;
        };
        let mut attachment = vm.attach().unwrap();
        // SAFETY: every local reference remains inside this attachment.
        let mut env = unsafe { attachment.raw_env() };
        crate::sandbox::register(&mut env).unwrap();
        super::super::scope(&mut env, |env| {
            let facts = Facts::read(dir.join("facts.txt").to_str().unwrap())?;
            let host = StdHost::with_counted_history().with_environment_type("SERVER");
            let _session = install(State::try_new(host, facts)?);
            let other = |env: &mut JNIEnv| {
                with(|state| {
                    let empty = HostRef::new(HostKind::GameValue, "client/stack/empty");
                    state.encode_value(env, Value::Host(empty), STACK).err()
                })
            };
            assert!(other(env).is_some(), "before the field was read");
            env.call_static_method(PROBE, "field", "()V", &[])
                .map_err(|_| crate::java_error(env))?;
            assert_eq!(
                with(|state| state.backend.host().unknown_host_call_count()),
                0
            );
            // A model's empty stack, say a slot's, need not be the field's object.
            let refused = other(env).expect("another empty stack");
            assert!(format!("{refused:?}").contains("may not be ItemStack.EMPTY"));
            env.call_static_method(PROBE, "field", "()V", &[])
                .map_err(|_| crate::java_error(env))?;
            Ok(())
        })
        .unwrap();
        attachment.detach().unwrap();
        // SAFETY: no active session or attached thread remains.
        unsafe { vm.destroy() }.unwrap();
        std::fs::remove_dir_all(out).unwrap();
    }

    /// `DISPENSER_REGISTRY.get(Items.BRUSH)` through the real placeholder and shims: one object,
    /// and only while nothing the session saw may have replaced it. The launch of the mod that asks
    /// is `tests/mixin.rs`'s `better_archeologys_brushes_get_the_vanilla_brush_behavior_*`.
    #[test]
    #[ignore = "requires pinned Fabric DECAF_MODMETA_SHIMS and DECAF_SCAN_LIBS_CP"]
    fn the_dispenser_map_answers_only_the_vanilla_brush() {
        use horizon_native_java::{GameMixins, LaunchMixinDecisions, PackScan, Selection};

        const DISPENSER: &str = "net/minecraft/world/level/block/DispenserBlock";
        const BEHAVIOR: &str = "net/minecraft/core/dispenser/DispenseItemBehavior";
        const ITEMS: &str = "net/minecraft/world/item/Items";
        const ITEM_DESC: &str = "Lnet/minecraft/world/item/Item;";
        const READ: &str =
            "net/minecraft/world/level/block/DispenserBlock#DISPENSER_REGISTRYLjava/util/Map;";
        const DRIVER: &str = "decaf/rt/Driver";
        const LOADER_DESC: &str = "Ldecaf/rt/ModClassLoader;";

        /// A class whose constant pool holds `text`, which is all the scan reads of it.
        fn class(text: &str) -> Vec<u8> {
            let mut class = vec![0xca, 0xfe, 0xba, 0xbe, 0, 0, 0, 69, 0, 2, 1];
            class.extend(u16::try_from(text.len()).unwrap().to_be_bytes());
            class.extend(text.as_bytes());
            class
        }
        fn read<'l>(
            env: &mut JNIEnv<'l>,
            owner: &str,
            field: &str,
            ty: &str,
        ) -> Result<JObject<'l>, String> {
            env.call_static_method(owner, format!("$decaf$get${field}"), format!("(){ty}"), &[])
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))
        }
        fn get<'l>(
            env: &mut JNIEnv<'l>,
            map: &JObject,
            key: &JObject,
        ) -> Result<JObject<'l>, String> {
            env.call_method(
                map,
                "get",
                "(Ljava/lang/Object;)Ljava/lang/Object;",
                &[JValue::Object(key)],
            )
            .and_then(|v| v.l())
            .map_err(|_| crate::java_error(env))
        }
        let total = || with(|state| state.backend.host().unknown_host_call_count());
        let exposed = || with(|state| state.backend.brush_behavior_exposed);
        let reopen = || with(|state| state.backend.brush_behavior_exposed = false);
        // Refused, naming the counted read, with nothing more counted, and never null.
        let refused = |env: &mut JNIEnv, map: &JObject, key: &JObject, what: &str| {
            let before = total();
            let refusal = get(env, map, key).map(|_| ()).expect_err(what);
            assert!(
                refusal.contains(READ) && refusal.contains("java/util/Map#get"),
                "{what}: {refusal}"
            );
            assert_eq!(total(), before, "{what}");
        };

        let dir = PathBuf::from(std::env::var_os("DECAF_MODMETA_SHIMS").unwrap());
        let Some((vm, out)) = bridge_fixture_with_shims(
            "the_dispenser_map_answers_only_the_vanilla_brush",
            Some(&dir),
        ) else {
            return;
        };
        let mut attachment = vm.attach().unwrap();
        // SAFETY: every local reference remains inside this attachment.
        let mut env = unsafe { attachment.raw_env() };
        crate::sandbox::register(&mut env).unwrap();
        let (plain, writer) = (class("demo"), class("DISPENSER_REGISTRY"));
        let mut earlier = None;
        for (side, scanned, proven) in [
            ("SERVER", Some(&plain), true),
            ("CLIENT", Some(&plain), true),
            // A pack that was not scanned, and a class in it that may write the map.
            ("SERVER", None, false),
            ("SERVER", Some(&writer), false),
        ] {
            super::super::scope(&mut env, |env| {
                let path = dir.join("facts.txt");
                let facts = Facts::read(path.to_str().unwrap())?;
                let host = StdHost::with_counted_history().with_environment_type(side);
                let _session = install(State::try_new(host, facts)?);
                with(|state| {
                    let (edit, target) = ("demo/Edit", "net/minecraft/world/level/Level");
                    let host = state.backend.host();
                    host.set_launch_mixin_decisions(
                        LaunchMixinDecisions::parse(&[format!("{edit}\t1\t{target}")]).unwrap(),
                    );
                    let rows = [(edit.to_owned(), [target.to_owned()].into())].into();
                    let mut selection = Selection::build(&rows, vec![], &|_| None);
                    let mut scan = PackScan::new(Vec::new());
                    if let Some(bytes) = scanned {
                        scan.add("demo/Mod.class", bytes);
                    }
                    // Only the empty scan leaves the bootstrap itself open.
                    assert_eq!(selection.prove_bootstrap(&scan).is_ok(), scanned.is_some());
                    host.install_game_mixins(GameMixins::Selected(selection.into()));
                    // As the loader does before a `main` entrypoint. A server ignores it.
                    host.begin_client_entrypoints();
                });
                // The placeholder answers for the running session's mod loader alone.
                let jars = env
                    .new_object_array(0, "java/lang/String", JObject::null())
                    .unwrap();
                let path = env.new_string(path.to_str().unwrap()).unwrap();
                let parent = env
                    .call_static_method(
                        "java/lang/ClassLoader",
                        "getSystemClassLoader",
                        "()Ljava/lang/ClassLoader;",
                        &[],
                    )
                    .and_then(|v| v.l())
                    .unwrap();
                let loader = env
                    .new_object(
                        "decaf/rt/ModClassLoader",
                        "([Ljava/lang/String;Ljava/lang/String;Ljava/lang/ClassLoader;)V",
                        &[
                            JValue::Object(&jars),
                            JValue::Object(&path),
                            JValue::Object(&parent),
                        ],
                    )
                    .map_err(|_| crate::java_error(env))?;
                let field = env
                    .get_static_field_id(DRIVER, "loader", LOADER_DESC)
                    .unwrap();
                env.set_static_field(DRIVER, field, JValue::Object(&loader))
                    .map_err(|_| crate::java_error(env))?;

                let brush = read(env, ITEMS, "BRUSH", ITEM_DESC)?;
                let stick = read(env, ITEMS, "STICK", ITEM_DESC)?;
                assert!(!is_placeholder(env, &brush) && !is_placeholder(env, &stick));
                assert_eq!(total(), 0);
                let map = read(env, DISPENSER, "DISPENSER_REGISTRY", "Ljava/util/Map;")?;
                assert!(is_placeholder(env, &map));
                assert_eq!(total(), 1, "the read is counted");
                if !proven {
                    refused(env, &map, &brush, "unproved");
                    return Ok(());
                }

                let behavior = get(env, &map, &brush)?;
                assert!(!behavior.is_null() && !is_placeholder(env, &behavior));
                assert!(env.is_instance_of(&behavior, BEHAVIOR).unwrap());
                let again = read(env, DISPENSER, "DISPENSER_REGISTRY", "Ljava/util/Map;")?;
                assert_eq!(total(), 2, "each read stays counted");
                let other = read(env, ITEMS, "BRUSH", ITEM_DESC)?;
                for (map, key) in [(&map, &brush), (&map, &other), (&again, &brush)] {
                    let same = get(env, map, key)?;
                    assert!(env.is_same_object(&same, &behavior).unwrap());
                }
                assert_eq!(total(), 2, "an answer is not counted");
                assert!(!exposed());

                // A map used as an unknown key also invalidates the map.
                refused(env, &map, &again, "placeholder key");
                assert!(exposed());
                reopen();
                // Passing the already adopted map to the game bypasses mint.
                let decoded = with(|state| state.decode_value(env, &map, "Ljava/util/Map;"));
                assert!(
                    decoded
                        .as_ref()
                        .is_ok_and(super::super::dispenser::is_registry)
                );
                assert!(exposed());
                refused(env, &map, &brush, "exposed to game");
                reopen();
                // Never absent. The game goes on from a refusal, so the brush is refused after it.
                for (key, what) in [(&stick, "stick"), (&JObject::null(), "null")] {
                    refused(env, &map, key, what);
                    assert!(exposed(), "{what}");
                    refused(env, &map, &brush, what);
                    reopen();
                }
                let refusal = env
                    .call_method(
                        &map,
                        "containsKey",
                        "(Ljava/lang/Object;)Z",
                        &[JValue::Object(&brush)],
                    )
                    .map(|_| ())
                    .map_err(|_| crate::java_error(env))
                    .unwrap_err();
                assert!(refusal.contains(READ), "{refusal}");
                assert!(exposed());
                reopen();

                // The calls that write the map: each is counted, and one for the brush ends it.
                let register = format!("(Lnet/minecraft/world/level/ItemLike;L{BEHAVIOR};)V");
                let projectile = "(Lnet/minecraft/world/level/ItemLike;)V";
                for (owner, name, desc, args, ends) in [
                    (
                        DISPENSER,
                        "registerBehavior",
                        register.as_str(),
                        vec![&stick, &behavior],
                        false,
                    ),
                    (
                        DISPENSER,
                        "registerBehavior",
                        register.as_str(),
                        vec![&brush, &behavior],
                        true,
                    ),
                    (
                        DISPENSER,
                        "registerProjectileBehavior",
                        projectile,
                        vec![&stick],
                        false,
                    ),
                    (
                        DISPENSER,
                        "registerProjectileBehavior",
                        projectile,
                        vec![&brush],
                        true,
                    ),
                    (BEHAVIOR, "bootStrap", "()V", vec![], true),
                ] {
                    let before = total();
                    let args: Vec<JValue> = args.into_iter().map(JValue::Object).collect();
                    env.call_static_method(owner, name, desc, &args)
                        .map_err(|_| crate::java_error(env))?;
                    let what = format!("{name} {ends}");
                    assert_eq!(total(), before + 1, "{what}");
                    assert_eq!(exposed(), ends, "{what}");
                    if ends {
                        refused(env, &map, &brush, &what);
                        reopen();
                    }
                    let same = get(env, &map, &brush)?;
                    assert!(env.is_same_object(&same, &behavior).unwrap(), "{what}");
                }

                // A map read under an earlier session's loader answers nothing in this one.
                if let Some(earlier) = earlier.replace(env.new_global_ref(&map).unwrap()) {
                    refused(env, &earlier, &brush, "another session's map");
                    reopen();
                    let same = get(env, &map, &brush)?;
                    assert!(env.is_same_object(&same, &behavior).unwrap());
                }
                // A Mixin selection that is no longer known.
                with(|state| {
                    let host = state.backend.host();
                    host.install_game_mixins(GameMixins::Pending);
                });
                refused(env, &map, &brush, "pending Mixins");
                Ok(())
            })
            .unwrap();
            let field = env
                .get_static_field_id(DRIVER, "loader", LOADER_DESC)
                .unwrap();
            env.set_static_field(DRIVER, field, JValue::Object(&JObject::null()))
                .unwrap();
        }
        drop(earlier);
        attachment.detach().unwrap();
        // SAFETY: no active session or attached thread remains.
        unsafe { vm.destroy() }.unwrap();
        std::fs::remove_dir_all(out).unwrap();
    }

    #[test]
    fn game_rule_carriers_require_pinned_facts_and_original_allocations() {
        use super::super::{FABRIC_BOOLEAN_BUILDER, FABRIC_RULE_BUILDER, GAME_RULE_CATEGORY};
        let mut facts = Facts::default();
        for class in [
            GAME_RULE_CATEGORY,
            FABRIC_RULE_BUILDER,
            FABRIC_BOOLEAN_BUILDER,
        ] {
            facts.insert_class(class, Shim::default());
        }
        facts.set_full_surface_digest(
            "c7d02f8d9c00c8cf17c54e7efd5bc67dc18f331bb140c76a0ae6fe20b8ec44cd",
        );
        let mut s = State::new(StdHost::with_counted_history(), facts);
        let field = route(
            GAME_RULE_CATEGORY,
            "DROPS",
            &format!("L{GAME_RULE_CATEGORY};"),
            RouteKind::StaticField,
        );
        let factory = route(
            FABRIC_RULE_BUILDER,
            "forBoolean",
            &format!("(Z)L{FABRIC_BOOLEAN_BUILDER};"),
            RouteKind::Static,
        );
        let category = s.backend.host().get_static(&field.member).unwrap();
        let builder = s
            .backend
            .host()
            .literal_game_rule_call(&factory.member, &[Value::Int(1)])
            .unwrap();
        for value in [category, builder] {
            let Value::Host(h) = &value else { panic!() };
            assert!(s.backend.host().verified_rule_handle(h));
            assert!(
                !s.backend
                    .host()
                    .verified_rule_handle(&HostRef::new(h.kind(), h.key()))
            );
            assert!(s.exact_shim_class(h).is_none());
            assert!(!s.should_session_pin(&value));
        }
    }

    #[test]
    #[ignore = "requires pinned Fabric DECAF_MODMETA_SHIMS and DECAF_SCAN_LIBS_CP"]
    fn game_rule_literal_sites() {
        let dir = PathBuf::from(std::env::var_os("DECAF_MODMETA_SHIMS").unwrap());
        let Some((vm, out)) = bridge_fixture_with_shims("game_rule_literal_sites", Some(&dir))
        else {
            return;
        };
        let mut attachment = vm.attach().unwrap();
        // SAFETY: all JNI references stay within this attachment.
        let mut env = unsafe { attachment.raw_env() };
        crate::sandbox::register(&mut env).unwrap();
        super::super::scope(&mut env, |env| {
            let path = dir.join("facts.txt");
            let facts = Facts::read(path.to_str().unwrap())?;
            let _session = install(State::try_new(StdHost::with_counted_history(),facts)?);
            let input = env.new_string(path.to_string_lossy()).unwrap();
            let array = env.call_static_method("decaf/rt/GameRuleProbe","run","(Ljava/lang/String;)[Ljava/lang/Object;", &[JValue::Object(&input)])
                .and_then(|v| v.l()).map_err(|_|crate::java_error(env))?;
            let array = JObjectArray::from(array);
            let builder = env.get_object_array_element(&array,0).unwrap();
            let bounded = env.get_object_array_element(&array,1).unwrap();
            let value = super::super::linked_value(env,&builder)?.unwrap();
            let Value::Host(h) = &value else { panic!("unlinked builder") };
            assert_eq!(h.kind(), HostKind::FabricBooleanRuleBuilder);
            let forged = Value::Host(HostRef::new(h.kind(),h.key()));
            assert!(super::super::java_for_or_why(env, forged, "Ljava/lang/Object;").is_err());
            let id = with(|s| s.backend.host().invoke(&route("net/minecraft/resources/Identifier","fromNamespaceAndPath",
                "(Ljava/lang/String;Ljava/lang/String;)Lnet/minecraft/resources/Identifier;",RouteKind::Static).member,
                &[Value::Ref(Some("example".into())), Value::Ref(Some("flag".into()))]).unwrap());
            let identifier = super::super::java_for_or_why(env,id.clone(),"Lnet/minecraft/resources/Identifier;")?;
            let rule = env.call_method(&builder,"buildAndRegister",
                "(Lnet/minecraft/resources/Identifier;)Lnet/minecraft/world/level/gamerules/GameRule;",
                &[JValue::Object(&identifier)]).and_then(|v|v.l()).map_err(|_|crate::java_error(env))?;
            for (rule,expected) in [(&rule,"example:flag"), (&bounded,"example:radius")] {
                let actual = env.call_method(rule,"id","()Ljava/lang/String;",&[])
                    .and_then(|v|v.l()).map_err(|_|crate::java_error(env))?;
                let text:String = env.get_string((&actual).into()).unwrap().into();
                assert_eq!(text,expected);
            }
            with(|s| {
                assert!(s.session_pins.contains_key(&s.handles.id(&id).unwrap()));
                assert!(!s.session_pins.contains_key(&s.handles.id(&value).unwrap()));
                assert_eq!(s.unknown_count(),0);
            });
            Ok(())
        }).unwrap();
        attachment.detach().unwrap();
        // SAFETY: the scope joined its reaper and the owner detached.
        unsafe { vm.destroy() }.unwrap();
        std::fs::remove_dir_all(out).unwrap();
    }

    #[test]
    fn chat_values_require_pinned_facts_and_fresh_identity_evidence() {
        let mut facts = Facts::default();
        let style = super::super::STYLE;
        let colour = super::super::TEXT_COLOR;
        facts.insert_class(style, Shim::default());
        facts.insert_class(colour, Shim::default());
        facts.set_full_surface_digest(
            "c7d02f8d9c00c8cf17c54e7efd5bc67dc18f331bb140c76a0ae6fe20b8ec44cd",
        );
        for class in [style, colour] {
            assert!(!audited_object_classes(&facts).contains(&class));
        }
        let mut s = State::new(StdHost::with_counted_history(), facts);
        for (class, name) in [(style, "EMPTY"), (colour, "BLACK")] {
            let field = route(class, name, &format!("L{class};"), RouteKind::StaticField);
            let value = s.backend.host().get_static(&field.member).unwrap();
            let Value::Host(h) = &value else {
                panic!("not a chat handle")
            };
            assert_eq!(h.chat_value_class(), Some(class));
            assert!(s.exact_shim_class(h).is_none());
            assert!(!s.should_session_pin(&value));
        }
        let rgb = route(
            colour,
            "fromRgb",
            &format!("(I)L{colour};"),
            RouteKind::Static,
        );
        let mut fresh = || {
            s.backend
                .host()
                .invoke(&rgb.member, &[Value::Int(7)])
                .unwrap()
        };
        let left = fresh();
        let right = fresh();
        assert_eq!(left, right);
        s.handles.insert(1, left.clone(), false);
        s.handles.insert(2, right.clone(), false);
        assert_eq!(s.handles.id(&left), Some(1));
        assert_eq!(s.handles.id(&right), Some(2));
        s.handles.remove(1);
        assert_eq!(s.handles.id(&left), None);
        assert_eq!(s.handles.id(&right), Some(2));
        let untrusted = Value::Host(HostRef::new(
            HostKind::GameValue,
            "client/text-color/§#000007",
        ));
        assert_eq!(s.handles.id(&untrusted), None);
    }

    // The first Identifier registration in *each* installation materializes a
    // ResourceKey. Exercise both JNI ABIs directly, independent of shim codegen.
    #[test]
    #[ignore = "requires pinned Fabric DECAF_MODMETA_SHIMS and DECAF_SCAN_LIBS_CP"]
    fn identifier_registration_dispatches_once() {
        let dir = PathBuf::from(std::env::var_os("DECAF_MODMETA_SHIMS").unwrap());
        let Some((vm, out)) =
            bridge_fixture_with_shims("identifier_registration_dispatches_once", Some(&dir))
        else {
            return;
        };
        let mut attachment = vm.attach().unwrap();
        // SAFETY: all JNI references stay within this attachment.
        let mut env = unsafe { attachment.raw_env() };
        crate::sandbox::register(&mut env).unwrap();
        for (name, result) in [
            ("register", "Ljava/lang/Object;"),
            ("registerForHolder", "Lnet/minecraft/core/Holder$Reference;"),
        ] {
            for (lane, input) in [
                (false, "fixture:once"),
                (true, "fixture:once"),
                (false, "fabric:default"),
                (true, "fabric:default"),
            ] {
                let key = super::super::scope(&mut env, |env| {
                    let facts = Facts::read(dir.join("facts.txt").to_str().unwrap())?;
                    let _session = install(State::try_new(StdHost::with_counted_history(), facts)?);
                    let desc = format!("(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/Identifier;Ljava/lang/Object;){result}");
                    let route = with(|s| s.routes.declared("net/minecraft/core/Registry", name, &desc).unwrap());
                    let registry = env.call_static_method("net/minecraft/core/registries/BuiltInRegistries",
                        "$decaf$get$SOUND_EVENT", "()Lnet/minecraft/core/Registry;", &[])
                        .and_then(|v| v.l()).map_err(|_| crate::java_error(env))?;
                    let id = if input == "fabric:default" {
                        env.call_static_method("net/fabricmc/fabric/api/event/Event",
                            "$decaf$get$DEFAULT_PHASE", "()Lnet/minecraft/resources/Identifier;", &[])
                    } else {
                        let text = env.new_string(input).unwrap();
                        env.call_static_method("net/minecraft/resources/Identifier", "parse",
                            "(Ljava/lang/String;)Lnet/minecraft/resources/Identifier;", &[JValue::Object(&text)])
                    }.and_then(|v| v.l()).map_err(|_| crate::java_error(env))?;
                    let object = env.new_object("java/lang/Object", "()V", &[]).unwrap();
                    let args = env.new_object_array(3, "java/lang/Object", JObject::null()).unwrap();
                    let mut handles = [0; 3];
                    for (i, arg) in [&registry, &id, &object].into_iter().enumerate() {
                        env.set_object_array_element(&args, i as i32, arg).unwrap();
                        if lane {
                            handles[i] = env.call_static_method("decaf/rt/Bridge", "linkHandle",
                                "(Ljava/lang/Object;)J", &[JValue::Object(arg)])
                                .and_then(|v| v.j()).map_err(|_| crate::java_error(env))?;
                        }
                    }
                    with(|s| {
                        if !lane {
                            // Reject malformed boxed calls before dispatch, as object3 does.
                            assert!(matches!(s.boxed_answer(env, route, None, &registry, Some(&args)),
                                Err(Fail::Refuse(_))));
                            let extra = env.new_object_array(4, "java/lang/Object", JObject::null()).unwrap();
                            assert!(matches!(s.boxed_answer(env, route, None, &JObject::null(), Some(&extra)),
                                Err(Fail::Refuse(_))));
                        }
                        assert!(!s.initialized.contains("net/minecraft/resources/ResourceKey"));
                        assert!(s.backend.host().registrations().is_empty());
                    });
                    // Two intentional, identical calls must produce two rows.
                    for expected in 1..=2 {
                        let before = with(|s| s.backend.host_calls);
                        let answer = if lane {
                            env.call_static_method("decaf/rt/Bridge", "object3", "(IJJJJ)Ljava/lang/Object;",
                                &[JValue::Int(route), JValue::Long(0), JValue::Long(handles[0]),
                                  JValue::Long(handles[1]), JValue::Long(handles[2])])
                        } else {
                            env.call_static_method("decaf/rt/Bridge", "call",
                                "(ILjava/lang/Object;[Ljava/lang/Object;)Ljava/lang/Object;",
                                &[JValue::Int(route), JValue::Object(&JObject::null()), JValue::Object(&args)])
                        }.and_then(|v| v.l()).map_err(|_| crate::java_error(env))?;
                        with(|s| {
                            let calls = s.backend.host_calls - before;
                            let rows = s.backend.host().registrations();
                            assert_eq!((calls, rows.len()), (1, expected), "{name} {input} lane={lane}");
                            let row = &rows[expected - 1];
                            assert_eq!(row.registry, "minecraft:sound_event");
                            assert_eq!(row.id, input);
                        });
                        if name == "register" {
                            assert!(env.is_same_object(&answer, &object).unwrap());
                        } else {
                            let value = env.call_method(&answer, "value", "()Ljava/lang/Object;", &[])
                                .and_then(|v| v.l()).map_err(|_| crate::java_error(env))?;
                            assert!(env.is_same_object(&value, &object).unwrap());
                        }
                    }
                    with(|s| {
                        let registry = s.decode_value(env, &registry, "Ljava/lang/Object;").unwrap();
                        let location = s.decode_value(env, &id, "Ljava/lang/Object;").unwrap();
                        let key = s.backend.host().registration_key(&registry, &location).unwrap();
                        let handle = s.handles.id(&key).unwrap();
                        assert_eq!(s.unknown_count(), 0);
                        assert!(s.refusals.is_empty());
                        let pin = s.session_pins.get(&handle).expect("registered key not pinned");
                        Ok(env.new_weak_ref(pin.as_obj()).unwrap().unwrap())
                    })
                }).unwrap();
                // A key owned by the old registry must not survive into the next session.
                env.call_static_method("java/lang/System", "gc", "()V", &[])
                    .unwrap();
                assert!(key.is_garbage_collected(&env).unwrap());
            }
        }
        attachment.detach().unwrap();
        // SAFETY: all installations have closed and the owner detached.
        unsafe { vm.destroy() }.unwrap();
        std::fs::remove_dir_all(out).unwrap();
    }

    /// `MutableComponent.withStyle(UnaryOperator)` and the two events of a click-to-copy text, on
    /// the pinned shims (`bridge/chat_events.rs`).
    #[test]
    #[ignore = "requires pinned Fabric DECAF_MODMETA_SHIMS and DECAF_SCAN_LIBS_CP"]
    fn click_to_copy_text() {
        use super::super::chat_events::ChatEvent;
        const FIXTURE: &str = "decaf/rt/ClickToCopy";
        let dir = PathBuf::from(std::env::var_os("DECAF_MODMETA_SHIMS").unwrap());
        let Some((vm, out)) = bridge_fixture_with_shims("click_to_copy_text", Some(&dir)) else {
            return;
        };
        let mut attachment = vm.attach().unwrap();
        // SAFETY: all JNI references stay within this attachment.
        let mut env = unsafe { attachment.raw_env() };
        crate::sandbox::register(&mut env).unwrap();
        super::super::scope(&mut env, |env| {
            let facts = Facts::read(dir.join("facts.txt").to_str().unwrap())?;
            let host = StdHost::with_counted_history().with_environment_type("SERVER");
            let _session = install(State::try_new(host, facts)?);
            let marks = || with(|s| (s.unknown_count(), s.refusals.len()));

            let events = env
                .call_static_method(FIXTURE, "exact", "()[Ljava/lang/Object;", &[])
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            assert_eq!(marks(), (0, 0));
            let events = JObjectArray::from(events);
            let copy = env.get_object_array_element(&events, 0).unwrap();
            let show = env.get_object_array_element(&events, 1).unwrap();
            let shown = env.get_object_array_element(&events, 2).unwrap();
            let own = env.get_object_array_element(&events, 3).unwrap();
            with(|s| {
                assert!(matches!(
                    s.chat_event(env, &copy).unwrap(),
                    Some(ChatEvent::CopyToClipboard(text)) if text == "42"
                ));
                let Some(ChatEvent::ShowText(text)) = s.chat_event(env, &show).unwrap() else {
                    panic!("no hover text")
                };
                // The very component, so what is appended to it later shows.
                let text = s.encode_value(env, text, "Ljava/lang/Object;").unwrap();
                assert!(env.is_same_object(&text, &shown).unwrap());
                // A mod's own Component has no text here, and a component is no event.
                assert!(s.chat_event(env, &own).unwrap().is_none());
                assert!(s.chat_event(env, &shown).unwrap().is_none());
            });
            assert_eq!(marks(), (0, 0));

            // `KUtil.clickToCopy`, and all that a style must do with the events.
            const MUTABLE: &str = "Lnet/minecraft/network/chat/MutableComponent;";
            let text = env
                .call_static_method(FIXTURE, "linked", format!("(){MUTABLE}"), &[])
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            let collections = with(|s| s.backend.host().collection_count());
            env.call_static_method(FIXTURE, "garbage", "()V", &[])
                .map_err(|_| crate::java_error(env))?;
            super::super::collection_point()?;
            assert!(with(|s| s.backend.host().collection_count()) > collections);
            env.call_static_method(
                FIXTURE,
                "collected",
                format!("({MUTABLE})V"),
                &[JValue::Object(&text)],
            )
            .map_err(|_| crate::java_error(env))?;
            with(|s| {
                let value = s.decode_value(env, &text, MUTABLE).unwrap();
                let sent = s.backend.host().styled_literal(&value).unwrap();
                assert_eq!(sent.text, "42");
                assert_eq!(
                    sent.component.as_deref(),
                    Some(
                        r#"{"text":"42","click_event":{"action":"copy_to_clipboard","value":"42"},"hover_event":{"action":"show_text","value":{"translate":"chat.copy.click"}},"insertion":"42"}"#
                    )
                );
            });
            assert_eq!(marks(), (0, 0));

            // The host keeps a text after Java dropped every object of it.
            for cycle in [false, true] {
                let text = env
                    .call_static_method(
                        FIXTURE,
                        "hostKept",
                        format!("(Z){MUTABLE}"),
                        &[JValue::Bool(cycle.into())],
                    )
                    .and_then(|v| v.l())
                    .map_err(|_| crate::java_error(env))?;
                let value = with(|s| {
                    let value = s.decode_value(env, &text, MUTABLE).unwrap();
                    s.backend.host().retain(&value);
                    value
                });
                let gone = env.new_weak_ref(&text).unwrap().unwrap();
                env.delete_local_ref(text).unwrap();
                for _ in 0..4 {
                    env.call_static_method("java/lang/System", "gc", "()V", &[])
                        .unwrap();
                }
                assert!(gone.is_garbage_collected(env).unwrap(), "cycle {cycle}");
                let Value::Host(component) = &value else {
                    panic!("{value:?}")
                };
                // The style crosses before its component does.
                let style = with(|s| {
                    let style = s
                        .backend
                        .host()
                        .stored_component_style(component)
                        .cloned()
                        .unwrap();
                    s.encode_value(env, style, "Lnet/minecraft/network/chat/Style;")
                        .unwrap()
                });
                let text = with(|s| s.encode_value(env, value.clone(), MUTABLE).unwrap());
                let stored = env
                    .call_method(&text, "getStyle", "()Lnet/minecraft/network/chat/Style;", &[])
                    .and_then(|v| v.l())
                    .map_err(|_| crate::java_error(env))?;
                assert!(env.is_same_object(&stored, &style).unwrap(), "cycle {cycle}");
                env.call_static_method(
                    FIXTURE,
                    "madeAgain",
                    format!("({MUTABLE}Z)V"),
                    &[JValue::Object(&text), JValue::Bool(cycle.into())],
                )
                .map_err(|_| crate::java_error(env))?;
                with(|s| {
                    assert!(s.chat_events_in_progress.is_empty());
                    s.backend.host().release(&value);
                });
            }
            assert_eq!(marks(), (0, 0));

            env.call_static_method(FIXTURE, "keepLinked", "()V", &[])
                .map_err(|_| crate::java_error(env))?;
            assert_eq!(marks(), (0, 0));

            // Each is counted or refused, and leaves the component's style as it was.
            for case in [
                "otherClick",
                "ownHover",
                "otherHover",
                "nullValues",
                "nullOperator",
                "nullStyle",
                "notAStyle",
            ] {
                let before = marks();
                env.call_static_method(FIXTURE, case, "()V", &[])
                    .map_err(|_| crate::java_error(env))?;
                assert_ne!(marks(), before, "{case}");
            }

            // A Mixin that may change `withStyle`, an event or `Style`: none of them runs here.
            with(|s| {
                s.backend
                    .host()
                    .install_game_mixins(horizon_native_java::GameMixins::Pending)
            });
            for case in [
                "operatorKept",
                "constructorKept",
                "withEventKept",
                "getEventKept",
            ] {
                let before = marks();
                env.call_static_method(FIXTURE, case, "()V", &[])
                    .map_err(|_| crate::java_error(env))?;
                assert_ne!(marks(), before, "{case}");
            }
            with(|s| assert!(s.chat_event(env, &copy).unwrap().is_none()));
            Ok(())
        })
        .unwrap();
        attachment.detach().unwrap();
        // SAFETY: no active session or attached thread remains.
        unsafe { vm.destroy() }.unwrap();
        std::fs::remove_dir_all(out).unwrap();
    }

    #[test]
    #[ignore = "requires pinned Fabric DECAF_MODMETA_SHIMS and DECAF_SCAN_LIBS_CP"]
    fn resource_key_sessions() {
        let dir = PathBuf::from(std::env::var_os("DECAF_MODMETA_SHIMS").unwrap());
        let Some((vm, out)) = bridge_fixture_with_shims("resource_key_sessions", Some(&dir)) else {
            return;
        };
        let mut attachment = vm.attach().unwrap();
        // SAFETY: all JNI references stay within this attachment.
        let mut env = unsafe { attachment.raw_env() };
        crate::sandbox::register(&mut env).unwrap();
        for input in ["fixture:session", "equipment_asset"].repeat(2) {
            let (owners, location, registry) = super::super::scope(&mut env, |env| {
                let facts = Facts::read(dir.join("facts.txt").to_str().unwrap())?;
                let host = StdHost::with_counted_history().with_environment_type("SERVER");
                let _session = install(State::try_new(host, facts)?);
                with(|s| s.backend.host().set_resource_key_pre_launch(true));
                let text = env.new_string(input).unwrap();
                let location = env.call_static_method(
                    "net/minecraft/resources/Identifier", "parse",
                    "(Ljava/lang/String;)Lnet/minecraft/resources/Identifier;", &[JValue::Object(&text)],
                ).and_then(|v| v.l()).map_err(|_| crate::java_error(env))?;
                // Cross the lane factory, then read through the release's boxed stub.
                let (route, id) = with(|s| {
                    let route = s.routes.declared("net/minecraft/resources/ResourceKey", "createRegistryKey",
                        "(Lnet/minecraft/resources/Identifier;)Lnet/minecraft/resources/ResourceKey;").unwrap();
                    let value = s.decode_value(env, &location, "Ljava/lang/Object;").unwrap();
                    (route, s.handles.id(&value).unwrap())
                });
                let key = env.call_static_method("decaf/rt/Bridge", "object1", "(IJJ)Ljava/lang/Object;",
                    &[JValue::Int(route), JValue::Long(0), JValue::Long(id)])
                    .and_then(|v| v.l()).map_err(|_| crate::java_error(env))?;
                with(|s| {
                    s.backend.host().set_resource_key_pre_launch(false);
                    s.promote_static_keys(env).unwrap();
                    let value = s.decode_value(env, &key, "Ljava/lang/Object;").unwrap();
                    assert_eq!(s.session_pins.contains_key(&s.handles.id(&value).unwrap()), input == "equipment_asset");
                });
                let name = env.call_method(&key, "registry", "()Lnet/minecraft/resources/Identifier;", &[])
                    .and_then(|v| v.l()).map_err(|_| crate::java_error(env))?;
                let registry = env.new_weak_ref(&name).unwrap().unwrap();
                env.delete_local_ref(name).unwrap();
                let read = env.call_method(&key,"identifier","()Lnet/minecraft/resources/Identifier;", &[])
                    .and_then(|v| v.l()).map_err(|_| crate::java_error(env))?;
                assert!(env.is_same_object(&read, &location).unwrap());
                // Call the scalar record factories against the unmodified release.
                // Rewriting either BlockItemId or ResourceKey invalidates the shim audit.
                let (tag_route, pair_route, key_id) = with(|s| {
                    let tag = s.routes.declared("net/minecraft/tags/TagKey", "create",
                        "(Lnet/minecraft/resources/ResourceKey;Lnet/minecraft/resources/Identifier;)Lnet/minecraft/tags/TagKey;").unwrap();
                    let pair = s.routes.declared("net/minecraft/references/BlockItemId", "create",
                        "(Lnet/minecraft/resources/Identifier;Lnet/minecraft/resources/Identifier;)Lnet/minecraft/references/BlockItemId;").unwrap();
                    let value = s.decode_value(env, &key, "Ljava/lang/Object;").unwrap();
                    (tag, pair, s.handles.id(&value).unwrap())
                });
                let mut create = |route, first| {
                    env.call_static_method("decaf/rt/Bridge", "object2", "(IJJJ)Ljava/lang/Object;",
                        &[JValue::Int(route), JValue::Long(0), JValue::Long(first), JValue::Long(id)])
                        .and_then(|v| v.l()).map_err(|_| crate::java_error(env))
                };
                let tag = create(tag_route, key_id)?;
                let pair = create(pair_route, id)?;
                for (owner, getter) in [(&tag, "registry"), (&pair, "block"), (&pair, "item")] {
                    let field = env.call_method(owner, getter, "()Lnet/minecraft/resources/ResourceKey;", &[])
                        .and_then(|v| v.l()).map_err(|_| crate::java_error(env))?;
                    let name = env.call_method(&field, "identifier", "()Lnet/minecraft/resources/Identifier;", &[])
                        .and_then(|v| v.l()).map_err(|_| crate::java_error(env))?;
                    assert!(env.is_same_object(&name, &location).unwrap());
                    env.delete_local_ref(name).unwrap();
                    env.delete_local_ref(field).unwrap();
                }
                let weak = env.new_weak_ref(&read).unwrap().unwrap();
                env.delete_local_ref(read).unwrap();
                env.delete_local_ref(location).unwrap();
                with(|s| {
                    assert_eq!(s.backend.host().unknown_host_call_count(), 0);
                    assert!(s.refusals.is_empty());
                });
                Ok(([key, tag, pair], weak, registry))
            }).unwrap();
            // Even a retained carrier from the retired launch must lose its JNI edges.
            env.call_static_method("java/lang/System", "gc", "()V", &[])
                .unwrap();
            assert!(location.is_garbage_collected(&env).unwrap());
            assert!(registry.is_garbage_collected(&env).unwrap());
            for owner in owners {
                env.delete_local_ref(owner).unwrap();
            }
        }
        attachment.detach().unwrap();
        // SAFETY: all installations have closed and the owner detached.
        unsafe { vm.destroy() }.unwrap();
        std::fs::remove_dir_all(out).unwrap();
    }

    #[test]
    #[ignore = "requires pinned Fabric DECAF_MODMETA_SHIMS and DECAF_SCAN_LIBS_CP"]
    fn chat_value_identity() {
        let dir = PathBuf::from(std::env::var_os("DECAF_MODMETA_SHIMS").unwrap());
        let Some((vm, out)) = bridge_fixture_with_shims("chat_value_identity", Some(&dir)) else {
            return;
        };
        let mut attachment = vm.attach().unwrap();
        // SAFETY: all JNI references stay within this attachment.
        let mut env = unsafe { attachment.raw_env() };
        crate::sandbox::register(&mut env).unwrap();
        let mut previous = Vec::<jni::objects::GlobalRef>::new();
        for _ in 0..2 {
            super::super::scope(&mut env, |env| {
                let facts = Facts::read(dir.join("facts.txt").to_str().unwrap())?;
                for class in [super::super::STYLE, super::super::TEXT_COLOR] {
                    assert!(audited_object_classes(&facts).contains(&class));
                }
                let host = StdHost::with_counted_history().with_environment_type("SERVER");
                let _session = install(State::try_new(host, facts)?);
                let result = env.call_static_method(
                    "decaf/rt/ChatValues", "exercise", "()[Ljava/lang/Object;", &[],
                ).and_then(|v| v.l()).map_err(|_| crate::java_error(env))?;
                let array = JObjectArray::from(result);
                let len = env.get_array_length(&array).unwrap();
                assert_eq!(len, 8);
                let component = env.get_object_array_element(&array, 7).unwrap();
                let get = "()Lnet/minecraft/network/chat/Style;";
                let prior = env.call_method(&component, "getStyle", get, &[]).and_then(|v| v.l())
                    .map_err(|_| crate::java_error(env))?;
                super::super::collection_point()?;
                assert!(with(|s| s.backend.host().collection_count()) > 0);
                let after = env.call_method(&component, "getStyle", get, &[]).and_then(|v| v.l())
                    .map_err(|_| crate::java_error(env))?;
                assert!(env.is_same_object(&prior, &after).unwrap());
                assert!(env.call_method(&after, "isItalic", "()Z", &[]).and_then(|v| v.z()).unwrap());
                let mut held = Vec::new();
                for index in 0..len {
                    let obj = env.get_object_array_element(&array, index).unwrap();
                    if let Some(old) = previous.get(index as usize) {
                        assert!(!env.is_same_object(&obj, old).unwrap());
                        with(|s| assert!(matches!(
                            s.decode_value(env, old.as_obj(), "Ljava/lang/Object;"),
                            Err(Fail::Refuse(reason)) if reason.contains("stale cross-session exact shim")
                        )));
                    }
                    with(|s| {
                        let value = s.decode_value(env, &obj, "Ljava/lang/Object;").unwrap();
                        let id = s.handles.id(&value).unwrap();
                        assert_eq!(s.session_pins.contains_key(&id), index < 2);
                        let erased = s.encode_value(env, value, "Ljava/lang/Object;").unwrap();
                        assert!(env.is_same_object(&obj, &erased).unwrap());
                    });
                    held.push(env.new_global_ref(&obj).unwrap());
                }
                let style = super::super::STYLE;
                let colour = super::super::TEXT_COLOR;
                let styles = "Lnet/minecraft/network/chat/Style;";
                let colours = "Lnet/minecraft/network/chat/TextColor;";
                let (with_color, factory, get_value) = with(|s| {
                    assert_eq!(s.backend.host().unknown_host_call_count(), 0);
                    assert!(s.refusals.is_empty());
                    // Includes collisions with already-live trusted singletons.
                    for (key, desc) in [
                        ("client/style/", styles),
                        ("client/style/§l", styles),
                        ("client/style/§?", styles),
                        ("client/style/junk§l", styles),
                        ("client/style/§l§l", styles),
                        ("client/text-color/§6", colours),
                        ("client/text-color/§l", colours),
                        ("client/text-color/§#FFAA00", colours),
                    ] {
                        let untrusted = HostRef::new(HostKind::GameValue, key);
                        assert!(s.exact_shim_class(&untrusted).is_none());
                        assert!(!s.should_session_pin(&Value::Host(untrusted.clone())));
                        for value in [Value::Host(untrusted), Value::Ref(Some(key.into()))] {
                            assert!(matches!(s.encode_value(env, value, desc), Err(Fail::Refuse(_))));
                        }
                    }
                    for class in [style, colour] {
                        let other = HostRef::new(HostKind::JarObject, format!("{class}#1"));
                        assert!(s.exact_shim_class(&other).is_none());
                        assert!(!s.should_session_pin(&Value::Host(other)));
                    }
                    (
                        s.routes.declared(style, "withColor", &format!("(Lnet/minecraft/ChatFormatting;){styles}")).unwrap(),
                        s.routes.declared(colour, "fromRgb", &format!("(I){colours}")).unwrap(),
                        s.routes.declared(colour, "getValue", "()I").unwrap(),
                    )
                });
                // Also exercise the handle lanes and a hostile boxed call
                // passing a String whose text spells an enum marker.
                let rgb = env.call_static_method(
                    "decaf/rt/Bridge", "object1", "(IJJ)Ljava/lang/Object;",
                    &[JValue::Int(factory), JValue::Long(0), JValue::Long(234)],
                ).and_then(|v| v.l()).map_err(|_| crate::java_error(env))?;
                with(|s| {
                    let value = s.decode_value(env, &rgb, colours).unwrap();
                    let id = s.handles.id(&value).unwrap();
                    assert_eq!(lanes::invoke(s, None, get_value, id, []).unwrap(), 234);
                });
                let marker = env.new_string("enum/net/minecraft/ChatFormatting/WHITE").unwrap();
                let args = env.new_object_array(1, "java/lang/Object", &marker).unwrap();
                let calls = with(|s| s.backend.host_calls);
                assert!(env.call_static_method("decaf/rt/Bridge", "call",
                    "(ILjava/lang/Object;[Ljava/lang/Object;)Ljava/lang/Object;",
                    &[JValue::Int(with_color), JValue::Object(held[0].as_obj()), JValue::Object(&args)]
                ).is_err());
                let error = crate::java_error(env);
                assert!(error.contains("wrong chat argument"), "{error}");
                with(|s| {
                    assert_eq!(s.backend.host_calls, calls);
                    assert_eq!(s.refusals.len(), 1);
                    let value = s.decode_value(env, held[0].as_obj(), styles).unwrap();
                    let routes = std::mem::take(&mut s.routes);
                    assert!(matches!(s.encode_value(env, value, styles), Err(Fail::Refuse(_))));
                    s.routes = routes;
                });

                // Empty varargs have no construction evidence. Refuse
                // before mutation and preserve the prior stored Style.
                let empty_formats = env.new_object_array(0, "net/minecraft/ChatFormatting", JObject::null()).unwrap();
                let calls = with(|s| s.backend.host_calls);
                assert!(env.call_method(&component, "withStyle",
                    "([Lnet/minecraft/ChatFormatting;)Lnet/minecraft/network/chat/MutableComponent;",
                    &[JValue::Object(&empty_formats)]).is_err());
                let error = crate::java_error(env);
                assert!(error.contains("unknown empty formatting array identity"), "{error}");
                with(|s| {
                    assert_eq!(s.backend.host_calls, calls);
                    assert_eq!(s.refusals.len(), 2);
                    assert_eq!(s.backend.host().unknown_host_call_count(), 0);
                });
                let retained = env.call_method(&component, "getStyle", get, &[]).and_then(|v| v.l())
                    .map_err(|_| crate::java_error(env))?;
                assert!(env.is_same_object(&prior, &retained).unwrap());

                // Empty text's hash depends on an unmodelled identity.
                // Translation argument equality cannot be inferred from
                // serialized numbers. Neither observation may return zero.
                let mutable = "net/minecraft/network/chat/MutableComponent";
                let result = format!("()L{mutable};");
                let component = env.call_static_method("decaf/rt/ChatValues", "unknownHash", &result, &[])
                    .and_then(|v| v.l()).map_err(|_| crate::java_error(env))?;
                assert!(env.call_method(&component, "hashCode", "()I", &[]).is_err());
                let error = crate::java_error(env);
                assert!(error.contains("counted opaque result"), "{error}");
                with(|s| {
                    assert_eq!(s.backend.host().unknown_host_call_count(), 1);
                    let route = s.routes.declared(mutable, "hashCode", "()I").unwrap();
                    let value = s.decode_value(env, &component, "Ljava/lang/Object;").unwrap();
                    let recv = s.handles.id(&value).unwrap();
                    assert!(matches!(lanes::invoke(s, None, route, recv, []), Err(Fail::Counted)));
                    assert_eq!(s.backend.host().unknown_host_call_count(), 2);
                });
                let left = env.call_static_method("decaf/rt/ChatValues", "unknownEquality", &result, &[])
                    .and_then(|v| v.l()).map_err(|_| crate::java_error(env))?;
                let right = env.call_static_method("decaf/rt/ChatValues", "unknownEquality", &result, &[])
                    .and_then(|v| v.l()).map_err(|_| crate::java_error(env))?;
                let equals = "(Ljava/lang/Object;)Z";
                assert!(env.call_method(&left, "equals", equals, &[JValue::Object(&right)]).is_err());
                let error = crate::java_error(env);
                assert!(error.contains("counted opaque result"), "{error}");
                with(|s| {
                    assert_eq!(s.backend.host().unknown_host_call_count(), 3);
                    let route = s.routes.declared(mutable, "equals", equals).unwrap();
                    let identity = |s: &mut State, env: &mut JNIEnv, obj: &JObject| {
                        let value = s.decode_value(env, obj, "Ljava/lang/Object;").unwrap();
                        s.handles.id(&value).unwrap()
                    };
                    let recv = identity(s, env, &left);
                    let arg = identity(s, env, &right);
                    assert!(matches!(lanes::invoke(s, None, route, recv, [arg]), Err(Fail::Counted)));
                    assert_eq!(s.backend.host().unknown_host_call_count(), 4);
                    assert_eq!(s.refusals.len(), 2);
                });
                previous = held;
                Ok(())
            }).unwrap();
        }
        drop(previous);
        attachment.detach().unwrap();
        // SAFETY: both sessions have closed and the owner detached.
        unsafe { vm.destroy() }.unwrap();
        std::fs::remove_dir_all(out).unwrap();
    }

    #[test]
    #[ignore = "requires pinned Fabric DECAF_MODMETA_SHIMS and DECAF_SCAN_LIBS_CP"]
    fn equipment_record_initializer_identity() {
        let dir = PathBuf::from(std::env::var_os("DECAF_MODMETA_SHIMS").unwrap());
        let Some((vm, out)) =
            bridge_fixture_with_shims("equipment_record_initializer_identity", Some(&dir))
        else {
            return;
        };
        let mut attachment = vm.attach().unwrap();
        // SAFETY: JNI references stay within the attachment.
        let mut env = unsafe { attachment.raw_env() };
        crate::sandbox::register(&mut env).unwrap();
        super::super::scope(&mut env, |env| {
            let facts = Facts::read(dir.join("facts.txt").to_str().unwrap())?;
            let _session = install(State::try_new(StdHost::with_counted_history(), facts)?);

            let equip = "net/minecraft/world/item/equipment/Equippable";
            let builder = "net/minecraft/world/item/equipment/Equippable$Builder";
            let armor = "net/minecraft/world/item/equipment/ArmorMaterial";
            let slot = "net/minecraft/world/entity/EquipmentSlot";
            let holder = "net/minecraft/core/Holder";
            let key = "net/minecraft/resources/ResourceKey";
            let head = env
                .get_static_field(slot, "HEAD", format!("L{slot};"))
                .unwrap()
                .l()
                .unwrap();
            let iron = env
                .call_static_method(
                    "net/minecraft/sounds/SoundEvents",
                    "$decaf$get$ARMOR_EQUIP_IRON",
                    format!("()L{holder};"),
                    &[],
                )
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            let asset = env
                .call_static_method(
                    "net/minecraft/world/item/equipment/EquipmentAssets",
                    "$decaf$get$ROOT_ID",
                    format!("()L{key};"),
                    &[],
                )
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            let map = env.new_object("java/util/HashMap", "()V", &[]).unwrap();
            let material = env
                .new_object(
                    armor,
                    format!("(ILjava/util/Map;IL{holder};FFLnet/minecraft/tags/TagKey;L{key};)V"),
                    &[
                        JValue::Int(15),
                        JValue::Object(&map),
                        JValue::Int(9),
                        JValue::Object(&iron),
                        JValue::Float(2.0),
                        JValue::Float(0.0),
                        JValue::Object(&JObject::null()),
                        JValue::Object(&asset),
                    ],
                )
                .map_err(|_| crate::java_error(env))?;
            assert_eq!(
                env.call_method(&material, "enchantmentValue", "()I", &[])
                    .unwrap()
                    .i()
                    .unwrap(),
                9
            );
            assert_eq!(
                env.call_method(&material, "toughness", "()F", &[])
                    .unwrap()
                    .f()
                    .unwrap(),
                2.0
            );
            for (getter, ty, expected) in [
                ("defense", "java/util/Map", &map),
                ("equipSound", holder, &iron),
                ("assetId", key, &asset),
            ] {
                let actual = env
                    .call_method(&material, getter, format!("()L{ty};"), &[])
                    .and_then(|v| v.l())
                    .map_err(|_| crate::java_error(env))?;
                assert!(env.is_same_object(actual, expected).unwrap());
            }
            let b = env
                .call_static_method(
                    equip,
                    "builder",
                    format!("(L{slot};)L{builder};"),
                    &[JValue::Object(&head)],
                )
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            assert!(!is_placeholder(env, &b));
            let first = env
                .call_method(&b, "build", format!("()L{equip};"), &[])
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            for (field, expected) in [
                ("dispensable", true),
                ("swappable", true),
                ("damageOnHurt", true),
                ("equipOnInteract", false),
                ("canBeSheared", false),
            ] {
                assert_eq!(
                    env.call_method(&first, field, "()Z", &[])
                        .unwrap()
                        .z()
                        .unwrap(),
                    expected
                );
            }
            let generic = env
                .call_static_method(
                    "net/minecraft/sounds/SoundEvents",
                    "$decaf$get$ARMOR_EQUIP_GENERIC",
                    format!("()L{holder};"),
                    &[],
                )
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            for (name, ty, value) in [("setEquipSound", holder, &iron), ("setAsset", key, &asset)] {
                let same = env
                    .call_method(
                        &b,
                        name,
                        format!("(L{ty};)L{builder};"),
                        &[JValue::Object(value)],
                    )
                    .and_then(|v| v.l())
                    .map_err(|_| crate::java_error(env))?;
                assert!(env.is_same_object(same, &b).unwrap());
            }
            let mut build = || {
                env.call_method(&b, "build", format!("()L{equip};"), &[])
                    .and_then(|v| v.l())
                    .map_err(|_| crate::java_error(env))
            };
            let second = build()?;
            let third = build()?;
            assert!(!env.is_same_object(&second, &third).unwrap());
            for (obj, want) in [(&first, &generic), (&second, &iron)] {
                let held = env
                    .call_method(obj, "equipSound", format!("()L{holder};"), &[])
                    .unwrap()
                    .l()
                    .unwrap();
                assert!(env.is_same_object(held, want).unwrap());
            }
            for (getter, ty) in [
                ("assetId", "java/util/Optional"),
                ("shearingSound", holder),
                ("slot", slot),
            ] {
                let mut read = |object: &JObject| {
                    env.call_method(object, getter, format!("()L{ty};"), &[])
                        .unwrap()
                        .l()
                        .unwrap()
                };
                let v = read(&second);
                let other = read(&third);
                assert!(!v.is_null() && env.is_same_object(&v, other).unwrap());
                if getter == "assetId" {
                    let actual = env
                        .call_method(v, "get", "()Ljava/lang/Object;", &[])
                        .unwrap()
                        .l()
                        .unwrap();
                    assert!(env.is_same_object(actual, &asset).unwrap());
                }
            }
            with(|s| assert_eq!(s.unknown_count(), 0));
            Ok(())
        })
        .unwrap();
        attachment.detach().unwrap();
        // SAFETY: session closed and owner detached.
        unsafe { vm.destroy() }.unwrap();
        std::fs::remove_dir_all(out).unwrap();
    }

    /// `Equippable.Builder.setDamageOnHurt` stores its argument. Once a counted call has answered
    /// a number or a boolean, only a literal given to a builder of the same straight-line code is
    /// known. Anything else, another setter and a selected Mixin stay counted.
    #[test]
    #[ignore = "requires pinned Fabric DECAF_MODMETA_SHIMS and DECAF_SCAN_LIBS_CP"]
    fn equipment_damage_literals() {
        let dir = PathBuf::from(std::env::var_os("DECAF_MODMETA_SHIMS").unwrap());
        let Some((vm, out)) = bridge_fixture_with_shims("equipment_damage_literals", Some(&dir))
        else {
            return;
        };
        let mut attachment = vm.attach().unwrap();
        // SAFETY: JNI references stay within the attachment.
        let mut env = unsafe { attachment.raw_env() };
        crate::sandbox::register(&mut env).unwrap();
        super::super::scope(&mut env, |env| {
            let facts = Facts::read(dir.join("facts.txt").to_str().unwrap())?;
            let _session = install(State::try_new(StdHost::with_counted_history(), facts)?);
            let probe = "decaf/rt/EquipmentLiteralsProbe";
            let equip = "net/minecraft/world/item/equipment/Equippable";
            let slot = "net/minecraft/world/entity/EquipmentSlot";
            let holder = "net/minecraft/core/Holder";
            for step in ["verify", "install"] {
                let done = env
                    .call_static_method(probe, step, "()V", &[])
                    .map_err(|_| crate::java_error(env));
                assert!(done.is_ok(), "{step}: {done:?}");
            }
            let head = env
                .get_static_field(slot, "HEAD", format!("L{slot};"))
                .unwrap()
                .l()
                .unwrap();
            let iron = env
                .call_static_method(
                    "net/minecraft/sounds/SoundEvents",
                    "$decaf$get$ARMOR_EQUIP_IRON",
                    format!("()L{holder};"),
                    &[],
                )
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;

            fn run<'l>(
                env: &mut JNIEnv<'l>,
                method: &str,
                slot: &JObject,
                sound: &JObject,
                flag: bool,
            ) -> Result<JObject<'l>, String> {
                env.call_static_method(
                    "decaf/rt/EquipmentLiteralsProbe$Runs",
                    method,
                    "(Lnet/minecraft/world/entity/EquipmentSlot;Lnet/minecraft/core/Holder;Z)\
                     Lnet/minecraft/world/item/equipment/Equippable;",
                    &[
                        JValue::Object(slot),
                        JValue::Object(sound),
                        JValue::Bool(u8::from(flag)),
                    ],
                )
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))
            }
            fn flag(env: &mut JNIEnv, record: &JObject, name: &str) -> bool {
                env.call_method(record, name, "()Z", &[])
                    .unwrap()
                    .z()
                    .unwrap()
            }
            let count = || with(|s| s.unknown_count());

            // No counted number or boolean yet: every value is the mod's own.
            for hurt in [false, true] {
                let record = run(env, "parameter", &head, &iron, hurt).unwrap();
                assert_eq!(flag(env, &record, "damageOnHurt"), hurt);
            }
            assert_eq!(count(), 0);

            with(|s| s.backend.host().mark_counted_numeric_for_test());
            for (method, hurt) in [("literal", false), ("guarded", false), ("set", true)] {
                let record = run(env, method, &head, &iron, true).unwrap();
                assert!(!is_placeholder(env, &record), "{method}");
                assert_eq!(flag(env, &record, "damageOnHurt"), hurt, "{method}");
                // The setter changed nothing else.
                assert!(flag(env, &record, "dispensable"), "{method}");
                assert!(flag(env, &record, "swappable"), "{method}");
                assert!(!flag(env, &record, "equipOnInteract"), "{method}");
                assert!(!flag(env, &record, "canBeSheared"), "{method}");
                for (getter, ty, want) in [("slot", slot, &head), ("equipSound", holder, &iron)] {
                    let held = env
                        .call_method(&record, getter, format!("()L{ty};"), &[])
                        .unwrap()
                        .l()
                        .unwrap();
                    assert!(env.is_same_object(held, want).unwrap(), "{method} {getter}");
                }
            }
            assert_eq!(count(), 0);

            // A boolean that may be a counted false, and a setter with no model.
            for (method, setter) in [
                ("parameter", "setDamageOnHurt"),
                ("swappable", "setSwappable"),
            ] {
                let before = count();
                let error = run(env, method, &head, &iron, false).unwrap_err();
                assert!(error.contains(setter), "{method}: {error}");
                assert!(count() > before, "{method}");
            }
            // The counted setter leaves no clean builder behind for a later build.
            let before = count();
            if let Ok(record) = run(env, "held", &head, &iron, false) {
                assert!(is_placeholder(env, &record));
            }
            assert!(count() > before);

            // A selected Mixin on either class: its 26.3 body may not be the one that runs.
            let target = env.new_string(equip).unwrap();
            env.call_static_method(
                "decaf/rt/GameMixins",
                "markTargeted",
                "(Ljava/lang/String;)V",
                &[JValue::Object(&target)],
            )
            .map_err(|_| crate::java_error(env))?;
            let before = count();
            assert!(run(env, "literal", &head, &iron, true).is_err());
            assert!(count() > before);
            Ok(())
        })
        .unwrap();
        attachment.detach().unwrap();
        // SAFETY: session closed and owner detached.
        unsafe { vm.destroy() }.unwrap();
        std::fs::remove_dir_all(out).unwrap();
    }

    /// Farmer's Delight's `SkilletItem.createAttributes(material, damage, speed)`, through the real
    /// `ModClassLoader`: after a counted number the list is still known, because each amount is
    /// shown to be a constant, or a constant plus the bonus of a vanilla material that the code
    /// names. One amount that is not shown leaves the whole list unknown.
    #[test]
    #[ignore = "requires pinned Fabric DECAF_MODMETA_SHIMS and DECAF_SCAN_LIBS_CP"]
    fn attribute_modifier_numbers() {
        let dir = PathBuf::from(std::env::var_os("DECAF_MODMETA_SHIMS").unwrap());
        let Some((vm, out)) = bridge_fixture_with_shims("attribute_modifier_numbers", Some(&dir))
        else {
            // The parent already required a successful child with exactly one pass.
            return;
        };
        let mut attachment = vm.attach().unwrap();
        // SAFETY: JNI references stay within the attachment.
        let mut env = unsafe { attachment.raw_env() };
        crate::sandbox::register(&mut env).unwrap();
        super::super::scope(&mut env, |env| {
            let path = dir.join("facts.txt");
            let facts = Facts::read(path.to_str().unwrap())?;
            let _session = install(State::try_new(StdHost::with_counted_history(), facts)?);
            let probe = "decaf/rt/AttributeNumbersProbe";
            let holder = "net/minecraft/core/Holder";
            let ident = "net/minecraft/resources/Identifier";
            let attributes = "net/minecraft/world/entity/ai/attributes/Attributes";
            let item = "net/minecraft/world/item/Item";
            env.call_static_method(probe, "verify", "()V", &[])
                .map_err(|_| crate::java_error(env))?;
            let path = env.new_string(path.to_str().unwrap()).unwrap();
            env.call_static_method(
                probe,
                "open",
                "(Ljava/lang/String;)V",
                &[JValue::Object(&path)],
            )
            .map_err(|_| crate::java_error(env))?;

            let count = || with(|s| s.unknown_count());
            let list = |env: &mut JNIEnv, method: &str| {
                let name = env.new_string(method).unwrap();
                let built = env
                    .call_static_method(
                        probe,
                        "run",
                        "(Ljava/lang/String;)Ljava/lang/Object;",
                        &[JValue::Object(&name)],
                    )
                    .and_then(|v| v.l())
                    .map_err(|_| crate::java_error(env))
                    .unwrap_or_else(|error| panic!("{method}: {error}"));
                assert!(!built.is_null(), "{method}");
                with(|s| s.known_attribute_list(env, &built)).unwrap()
            };
            let amounts = |env: &mut JNIEnv, method: &str| {
                list(env, method).map(|entries| {
                    entries
                        .iter()
                        .map(|entry| entry.amount.to_bits())
                        .collect::<Vec<_>>()
                })
            };
            let bits =
                |amounts: [f64; 3]| Some(amounts.iter().map(|x| x.to_bits()).collect::<Vec<_>>());
            let skillet = bits([7.0, f64::from(-3.1f32), 1.0]);
            let gold = bits([f64::from(0.1f32), f64::from(-2.0f32), 1.0]);

            // No counted number or boolean yet: every amount is the mod's own.
            for method in [
                "skillet",
                "picked",
                "copied",
                "cast",
                "own",
                "changed",
                "chosen",
                "branched",
                "reflected",
            ] {
                assert_eq!(amounts(env, method), skillet, "{method}");
            }
            assert_eq!(amounts(env, "gold"), gold);
            assert_eq!(
                amounts(env, "damageUnknown"),
                bits([2.0, f64::from(-3.1f32), 1.0])
            );
            let one = || Some(vec![1.0f64.to_bits()]);
            assert_eq!(amounts(env, "skipped"), one());
            assert_eq!(amounts(env, "skippedAll"), Some(vec![]));
            assert_eq!(amounts(env, "skippedElsewhere"), one());

            // An entry the bridge refused, before any counted number: the mod catches that and
            // builds the rest, which is not the game's list.
            let ty = format!("L{holder};");
            let missing = super::super::placeholder_value(&MethodRef {
                owner: "demo/Attributes".into(),
                name: "missing".into(),
                descriptor: format!("(){ty}"),
            });
            let missing = retrying(env, |s, env| s.encode_value(env, missing.clone(), &ty))
                .expect("encode the counted holder");
            assert!(is_placeholder(env, &missing));
            env.call_static_method(
                probe,
                "attribute",
                "(Ljava/lang/Object;)V",
                &[JValue::Object(&missing)],
            )
            .map_err(|_| crate::java_error(env))?;
            let name = env.new_string("refused").unwrap();
            // The later calls are counted: they give a placeholder or throw.
            match env.call_static_method(
                probe,
                "run",
                "(Ljava/lang/String;)Ljava/lang/Object;",
                &[JValue::Object(&name)],
            ) {
                Ok(built) => {
                    let built = built.l().unwrap();
                    let known = with(|s| s.known_attribute_list(env, &built)).unwrap();
                    assert_eq!(known, None);
                }
                Err(_) => drop(crate::java_error(env)),
            }

            with(|s| s.backend.host().mark_counted_numeric_for_test());
            let before = count();
            let entries = list(env, "skillet").expect("the skillet's list is known");
            assert_eq!(count(), before, "building or reading it counted a call");
            // The numbers and the constant are the code's, not a table's.
            assert_eq!(amounts(env, "gold"), gold);
            // Present and empty is not unknown.
            assert!(list(env, "empty").is_some_and(|entries| entries.is_empty()));

            assert_eq!(entries.len(), 3);
            let knockback = env
                .call_static_method(probe, "knockbackId", "()Ljava/lang/Object;", &[])
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            for (entry, (attribute, id, amount)) in entries.iter().zip([
                ("ATTACK_DAMAGE", Some("BASE_ATTACK_DAMAGE_ID"), 7.0),
                (
                    "ATTACK_SPEED",
                    Some("BASE_ATTACK_SPEED_ID"),
                    f64::from(-3.1f32),
                ),
                ("ATTACK_KNOCKBACK", None, 1.0),
            ]) {
                let mut read = |owner: &str, field: &str, ty: &str| {
                    env.call_static_method(
                        owner,
                        format!("$decaf$get${field}"),
                        format!("()L{ty};"),
                        &[],
                    )
                    .and_then(|v| v.l())
                    .map_err(|_| crate::java_error(env))
                };
                let want_attribute = read(attributes, attribute, holder)?;
                let want_id = match id {
                    Some(field) => read(item, field, ident)?,
                    None => env.new_local_ref(&knockback).unwrap(),
                };
                let (want_attribute, want_id) = with(|s| {
                    Ok::<_, Fail>((
                        s.decode_value(env, &want_attribute, &format!("L{holder};"))?,
                        s.decode_value(env, &want_id, &format!("L{ident};"))?,
                    ))
                })
                .unwrap();
                assert_eq!(entry.amount.to_bits(), amount.to_bits(), "{attribute}");
                assert_eq!(entry.attribute, want_attribute, "{attribute}");
                assert_eq!(entry.id, want_id, "{attribute}");
                assert_eq!(entry.operation, "ADD_VALUE", "{attribute}");
                assert_eq!(entry.slot, "MAINHAND", "{attribute}");
            }

            for method in [
                // The field holds IRON, but a method's branch, another field or a supplier gave it.
                "picked",
                "copied",
                "cast",
                "own",
                "changed",
                "chosen",
                "branched",
                "damageUnknown",
                "speedUnknown",
                // Reflection is other code between the call and its method.
                "reflected",
                // Each amount is known, and a false may have left an entry out.
                "skipped",
                "skippedAll",
                "skippedElsewhere",
            ] {
                assert!(list(env, method).is_none(), "{method}");
            }

            // A selected Mixin on a class the list is read through.
            let target = env
                .new_string("net/minecraft/world/entity/EquipmentSlotGroup")
                .unwrap();
            env.call_static_method(
                "decaf/rt/GameMixins",
                "markTargeted",
                "(Ljava/lang/String;)V",
                &[JValue::Object(&target)],
            )
            .map_err(|_| crate::java_error(env))?;
            assert!(list(env, "skillet").is_none());
            Ok(())
        })
        .unwrap();
        attachment.detach().unwrap();
        // SAFETY: session closed and owner detached.
        unsafe { vm.destroy() }.unwrap();
        std::fs::remove_dir_all(out).unwrap();
    }

    /// Wave 1220 P4 (`item_values.rs`): every record keeps the exact references it was given,
    /// the builder runs the real Guava list, `createAttributes` follows 26.3's offsets 0..139,
    /// and `WrittenBookContent` throws the game's own generation message. Nothing is counted.
    #[test]
    #[ignore = "requires pinned Fabric DECAF_MODMETA_SHIMS and DECAF_SCAN_LIBS_CP"]
    fn w1220_item_value_records() {
        let dir = PathBuf::from(std::env::var_os("DECAF_MODMETA_SHIMS").unwrap());
        let Some((vm, out)) = bridge_fixture_with_shims("w1220_item_value_records", Some(&dir))
        else {
            return;
        };
        let mut attachment = vm.attach().unwrap();
        // SAFETY: JNI references stay within the attachment.
        let mut env = unsafe { attachment.raw_env() };
        crate::sandbox::register(&mut env).unwrap();
        super::super::scope(&mut env, |env| {
            let facts = Facts::read(dir.join("facts.txt").to_str().unwrap())?;
            let _session = install(State::try_new(StdHost::with_counted_history(), facts)?);
            let ident = "net/minecraft/resources/Identifier";
            let op = "net/minecraft/world/entity/ai/attributes/AttributeModifier$Operation";
            let modifier_class = "net/minecraft/world/entity/ai/attributes/AttributeModifier";
            let attributes = "net/minecraft/world/entity/ai/attributes/Attributes";
            let iam = "net/minecraft/world/item/component/ItemAttributeModifiers";
            let builder = "net/minecraft/world/item/component/ItemAttributeModifiers$Builder";
            let display = "net/minecraft/world/item/component/ItemAttributeModifiers$Display";
            let group = "net/minecraft/world/entity/EquipmentSlotGroup";
            let holder = "net/minecraft/core/Holder";
            let armor_type = "net/minecraft/world/item/equipment/ArmorType";
            let key = "net/minecraft/resources/ResourceKey";
            let filterable = "net/minecraft/server/network/Filterable";
            let book = "net/minecraft/world/item/component/WrittenBookContent";
            let add3 = format!("(L{holder};L{modifier_class};L{group};)L{builder};");

            fn same(env: &mut JNIEnv, a: &JObject, b: &JObject) -> bool {
                env.is_same_object(a, b).unwrap()
            }
            fn read<'l>(env: &mut JNIEnv<'l>, obj: &JObject, name: &str, ty: &str) -> JObject<'l> {
                env.call_method(obj, name, format!("()L{ty};"), &[]).unwrap().l().unwrap()
            }
            fn entries<'l>(env: &mut JNIEnv<'l>, record: &JObject) -> Vec<JObject<'l>> {
                let list = read(env, record, "modifiers", "java/util/List");
                assert!(env.is_instance_of(&list, "com/google/common/collect/ImmutableList").unwrap());
                let n = env.call_method(&list, "size", "()I", &[]).unwrap().i().unwrap();
                (0..n)
                    .map(|i| {
                        env.call_method(&list, "get", "(I)Ljava/lang/Object;", &[JValue::Int(i)])
                            .unwrap()
                            .l()
                            .unwrap()
                    })
                    .collect()
            }
            let text = env.new_string("armor.test").unwrap();
            let id = env
                .call_static_method(
                    ident,
                    "withDefaultNamespace",
                    format!("(Ljava/lang/String;)L{ident};"),
                    &[JValue::Object(&text)],
                )
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            let add_value = env.get_static_field(op, "ADD_VALUE", format!("L{op};")).unwrap().l().unwrap();
            let modifier = env
                .new_object(
                    modifier_class,
                    format!("(L{ident};DL{op};)V"),
                    &[JValue::Object(&id), JValue::Double(2.5), JValue::Object(&add_value)],
                )
                .map_err(|_| crate::java_error(env))?;
            let held = read(env, &modifier, "id", ident);
            assert!(same(env, &held, &id));
            let held = read(env, &modifier, "operation", op);
            assert!(same(env, &held, &add_value));
            assert_eq!(env.call_method(&modifier, "amount", "()D", &[]).unwrap().d().unwrap(), 2.5);

            let armor_holder = env
                .call_static_method(attributes, "$decaf$get$ARMOR", format!("()L{holder};"), &[])
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            let head = env.get_static_field(group, "HEAD", format!("L{group};")).unwrap().l().unwrap();
            let b = env
                .call_static_method(iam, "builder", format!("()L{builder};"), &[])
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            assert!(!is_placeholder(env, &b));
            let chained = env
                .call_method(
                    &b,
                    "add",
                    &add3,
                    &[JValue::Object(&armor_holder), JValue::Object(&modifier), JValue::Object(&head)],
                )
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            assert!(same(env, &chained, &b));
            let built = env
                .call_method(&b, "build", format!("()L{iam};"), &[])
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            let list = entries(env, &built);
            assert_eq!(list.len(), 1);
            let shared = env
                .call_static_method(display, "attributeModifiers", format!("()L{display};"), &[])
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            let again = env
                .call_static_method(display, "attributeModifiers", format!("()L{display};"), &[])
                .unwrap()
                .l()
                .unwrap();
            assert!(same(env, &shared, &again));
            for (name, ty, want) in [
                ("attribute", holder, &armor_holder),
                ("modifier", modifier_class, &modifier),
                ("slot", group, &head),
                ("display", display, &shared),
            ] {
                let held = read(env, &list[0], name, ty);
                assert!(same(env, &held, want), "{name}");
            }

            // ArmorMaterial.createAttributes: defense from the map (0 when absent), toughness,
            // and knockback only when > 0 (NaN skips it too).
            let iron = env
                .call_static_method(
                    "net/minecraft/sounds/SoundEvents",
                    "$decaf$get$ARMOR_EQUIP_IRON",
                    format!("()L{holder};"),
                    &[],
                )
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            let asset = env
                .call_static_method(
                    "net/minecraft/world/item/equipment/EquipmentAssets",
                    "$decaf$get$ROOT_ID",
                    format!("()L{key};"),
                    &[],
                )
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            let helmet = env.get_static_field(armor_type, "HELMET", format!("L{armor_type};")).unwrap().l().unwrap();
            let chest = env.get_static_field(armor_type, "CHESTPLATE", format!("L{armor_type};")).unwrap().l().unwrap();
            let map = env.new_object("java/util/HashMap", "()V", &[]).unwrap();
            let three = env
                .call_static_method("java/lang/Integer", "valueOf", "(I)Ljava/lang/Integer;", &[JValue::Int(3)])
                .unwrap()
                .l()
                .unwrap();
            env.call_method(
                &map,
                "put",
                "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;",
                &[JValue::Object(&helmet), JValue::Object(&three)],
            )
            .unwrap();
            /// `new ArmorMaterial(15, defense, 9, sound, 2.0F, knockback, null, asset)`.
            fn material<'l>(
                env: &mut JNIEnv<'l>,
                defense: &JObject,
                sound: &JObject,
                asset: &JObject,
                knockback: f32,
            ) -> JObject<'l> {
                let armor = "net/minecraft/world/item/equipment/ArmorMaterial";
                env.new_object(
                    armor,
                    "(ILjava/util/Map;ILnet/minecraft/core/Holder;FFLnet/minecraft/tags/TagKey;Lnet/minecraft/resources/ResourceKey;)V",
                    &[
                        JValue::Int(15),
                        JValue::Object(defense),
                        JValue::Int(9),
                        JValue::Object(sound),
                        JValue::Float(2.0),
                        JValue::Float(knockback),
                        JValue::Object(&JObject::null()),
                        JValue::Object(asset),
                    ],
                )
                .unwrap()
            }
            let toughness = env
                .call_static_method(attributes, "$decaf$get$ARMOR_TOUGHNESS", format!("()L{holder};"), &[])
                .unwrap()
                .l()
                .unwrap();
            let knockback = env
                .call_static_method(attributes, "$decaf$get$KNOCKBACK_RESISTANCE", format!("()L{holder};"), &[])
                .unwrap()
                .l()
                .unwrap();
            for (resistance, slot, want) in [
                (0.0f32, &helmet, vec![(&armor_holder, 3.0), (&toughness, 2.0)]),
                (f32::NAN, &helmet, vec![(&armor_holder, 3.0), (&toughness, 2.0)]),
                (0.0f32, &chest, vec![(&armor_holder, 0.0), (&toughness, 2.0)]),
                (
                    0.1f32,
                    &helmet,
                    vec![(&armor_holder, 3.0), (&toughness, 2.0), (&knockback, f64::from(0.1f32))],
                ),
            ] {
                let m = material(env, &map, &iron, &asset, resistance);
                let made = env
                    .call_method(&m, "createAttributes", format!("(L{armor_type};)L{iam};"), &[JValue::Object(slot)])
                    .and_then(|v| v.l())
                    .map_err(|_| crate::java_error(env))?;
                let list = entries(env, &made);
                assert_eq!(list.len(), want.len());
                for (entry, (attribute, amount)) in list.iter().zip(want) {
                    let held = read(env, entry, "attribute", holder);
                    assert!(same(env, &held, attribute));
                    let modifier = read(env, entry, "modifier", modifier_class);
                    assert_eq!(env.call_method(&modifier, "amount", "()D", &[]).unwrap().d().unwrap(), amount);
                    let held = read(env, &modifier, "operation", op);
                    assert!(same(env, &held, &add_value));
                    let held = read(env, entry, "display", display);
                    assert!(same(env, &held, &shared));
                    let name = read(env, &modifier, "id", ident);
                    let name: JString = env
                        .call_method(&name, "toString", "()Ljava/lang/String;", &[])
                        .unwrap()
                        .l()
                        .unwrap()
                        .into();
                    let name: String = env.get_string(&name).unwrap().into();
                    let want = if same(env, slot, &helmet) { "minecraft:armor.helmet" } else { "minecraft:armor.chestplate" };
                    assert_eq!(name, want);
                }
            }

            // Filterable.passThrough and WrittenBookContent.
            let page = env.new_string("page").unwrap();
            let title = env
                .call_static_method(
                    filterable,
                    "passThrough",
                    format!("(Ljava/lang/Object;)L{filterable};"),
                    &[JValue::Object(&page)],
                )
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            let raw = read(env, &title, "raw", "java/lang/Object");
            assert!(same(env, &raw, &page));
            let filtered = read(env, &title, "filtered", "java/util/Optional");
            let empty = env
                .call_static_method("java/util/Optional", "empty", "()Ljava/util/Optional;", &[])
                .unwrap()
                .l()
                .unwrap();
            assert!(same(env, &filtered, &empty));
            let author = env.new_string("author").unwrap();
            let pages = env.new_object("java/util/ArrayList", "()V", &[]).unwrap();
            let ctor = format!("(L{filterable};Ljava/lang/String;ILjava/util/List;Z)V");
            for generation in [4, -1] {
                let thrown = env.new_object(
                    book,
                    &ctor,
                    &[
                        JValue::Object(&title),
                        JValue::Object(&author),
                        JValue::Int(generation),
                        JValue::Object(&pages),
                        JValue::Bool(1),
                    ],
                );
                assert!(thrown.is_err());
                assert_eq!(
                    crate::java_error(env),
                    format!(
                        "java.lang.IllegalArgumentException: Generation was {generation}, but must be between 0 and 3"
                    )
                );
            }
            let written = env
                .new_object(
                    book,
                    &ctor,
                    &[
                        JValue::Object(&title),
                        JValue::Object(&author),
                        JValue::Int(2),
                        JValue::Object(&pages),
                        JValue::Bool(1),
                    ],
                )
                .map_err(|_| crate::java_error(env))?;
            for (name, ty, want) in [
                ("title", filterable, &title),
                ("author", "java/lang/String", &author),
                ("pages", "java/util/List", &pages),
            ] {
                let held = read(env, &written, name, ty);
                assert!(same(env, &held, want), "{name}");
            }
            assert_eq!(env.call_method(&written, "generation", "()I", &[]).unwrap().i().unwrap(), 2);
            assert!(env.call_method(&written, "resolved", "()Z", &[]).unwrap().z().unwrap());

            // A mod's own ToolMaterial: the record keeps its arguments (null tags included).
            let tool = env
                .new_object(
                    "net/minecraft/world/item/ToolMaterial",
                    "(Lnet/minecraft/tags/TagKey;IFFILnet/minecraft/tags/TagKey;)V",
                    &[
                        JValue::Object(&JObject::null()),
                        JValue::Int(2031),
                        JValue::Float(9.5),
                        JValue::Float(4.25),
                        JValue::Int(15),
                        JValue::Object(&JObject::null()),
                    ],
                )
                .map_err(|_| crate::java_error(env))?;
            assert_eq!(env.call_method(&tool, "durability", "()I", &[]).unwrap().i().unwrap(), 2031);
            assert_eq!(env.call_method(&tool, "speed", "()F", &[]).unwrap().f().unwrap(), 9.5);
            assert_eq!(
                env.call_method(&tool, "attackDamageBonus", "()F", &[]).unwrap().f().unwrap(),
                4.25
            );
            assert_eq!(env.call_method(&tool, "enchantmentValue", "()I", &[]).unwrap().i().unwrap(), 15);
            let tags = read(env, &tool, "repairItems", "net/minecraft/tags/TagKey");
            assert!(tags.is_null());

            // Farmer's Delight `KnifeItem.createAttributes(material, damage, speed)`, call by call:
            // each modifier keeps the one object its `Item` field holds.
            let bonus = env.call_method(&tool, "attackDamageBonus", "()F", &[]).unwrap().f().unwrap();
            let mainhand = env.get_static_field(group, "MAINHAND", format!("L{group};")).unwrap().l().unwrap();
            let b = env
                .call_static_method(iam, "builder", format!("()L{builder};"), &[])
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            let mut ids = Vec::new();
            for (attribute, field, text, amount) in [
                ("ATTACK_DAMAGE", "BASE_ATTACK_DAMAGE_ID", "base_attack_damage", f64::from(0.5f32 + bonus)),
                ("ATTACK_SPEED", "BASE_ATTACK_SPEED_ID", "base_attack_speed", f64::from(-2.0f32)),
            ] {
                let held = env
                    .call_static_method(attributes, format!("$decaf$get${attribute}"), format!("()L{holder};"), &[])
                    .and_then(|v| v.l())
                    .map_err(|_| crate::java_error(env))?;
                let mut reads = Vec::new();
                for _ in 0..2 {
                    let id = env
                        .call_static_method(
                            "net/minecraft/world/item/Item",
                            format!("$decaf$get${field}"),
                            format!("()L{ident};"),
                            &[],
                        )
                        .and_then(|v| v.l())
                        .map_err(|_| crate::java_error(env))?;
                    assert!(!is_placeholder(env, &id), "{field}");
                    reads.push(id);
                }
                assert!(same(env, &reads[0], &reads[1]), "{field}");
                let path = env.new_string(text).unwrap();
                let made = env
                    .call_static_method(
                        ident,
                        "withDefaultNamespace",
                        format!("(Ljava/lang/String;)L{ident};"),
                        &[JValue::Object(&path)],
                    )
                    .and_then(|v| v.l())
                    .map_err(|_| crate::java_error(env))?;
                assert!(!same(env, &reads[0], &made), "{field}");
                assert!(
                    env.call_method(&reads[0], "equals", "(Ljava/lang/Object;)Z", &[JValue::Object(&made)])
                        .unwrap()
                        .z()
                        .unwrap(),
                    "{field}"
                );
                let modifier = env
                    .new_object(
                        modifier_class,
                        format!("(L{ident};DL{op};)V"),
                        &[JValue::Object(&reads[0]), JValue::Double(amount), JValue::Object(&add_value)],
                    )
                    .map_err(|_| crate::java_error(env))?;
                env.call_method(
                    &b,
                    "add",
                    &add3,
                    &[JValue::Object(&held), JValue::Object(&modifier), JValue::Object(&mainhand)],
                )
                .map_err(|_| crate::java_error(env))?;
                ids.push((reads.remove(0), amount));
            }
            let built = env
                .call_method(&b, "build", format!("()L{iam};"), &[])
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            let list = entries(env, &built);
            assert_eq!(list.len(), ids.len());
            for (entry, (id, amount)) in list.iter().zip(&ids) {
                let modifier = read(env, entry, "modifier", modifier_class);
                let held = read(env, &modifier, "id", ident);
                assert!(same(env, &held, id));
                assert_eq!(env.call_method(&modifier, "amount", "()D", &[]).unwrap().d().unwrap(), *amount);
                let held = read(env, entry, "slot", group);
                assert!(same(env, &held, &mainhand));
            }
            with(|s| assert_eq!(s.unknown_count(), 0));
            // A selected game-target mixin on Filterable: its 26.3 body is no longer known to be
            // the one that runs, so passThrough is counted (a placeholder), not answered.
            let target = env.new_string("net.minecraft.server.network.Filterable").unwrap();
            env.call_static_method(
                "decaf/rt/GameMixins",
                "markTargeted",
                "(Ljava/lang/String;)V",
                &[JValue::Object(&target)],
            )
            .unwrap();
            let counted = env
                .call_static_method(
                    filterable,
                    "passThrough",
                    format!("(Ljava/lang/Object;)L{filterable};"),
                    &[JValue::Object(&page)],
                )
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            assert!(is_placeholder(env, &counted));
            with(|s| assert_eq!(s.unknown_count(), 1));
            Ok(())
        })
        .unwrap();
        attachment.detach().unwrap();
        // SAFETY: session closed and owner detached.
        unsafe { vm.destroy() }.unwrap();
        std::fs::remove_dir_all(out).unwrap();
    }

    /// Farmer's Delight `FuelItem.<init>(Properties, int)`, offsets 5..23: `new
    /// CookingFuel(new ResolvableInt.Constant(ticks), ResolvableFloat.fromKey(key))`. The records
    /// keep the exact references and count nothing. Every member left out still counts, a
    /// placeholder key is refused, and a selected Mixin on a class counts what that class answers.
    #[test]
    #[ignore = "requires pinned Fabric DECAF_MODMETA_SHIMS and DECAF_SCAN_LIBS_CP"]
    fn cooking_fuel_records() {
        const KEY: &str = "Lnet/minecraft/resources/ResourceKey;";
        const INTS: &str =
            "net/minecraft/world/level/storage/loot/providers/number/ints/ResolvableInt";
        const FLOATS: &str =
            "net/minecraft/world/level/storage/loot/providers/number/floats/ResolvableFloat";
        const FUEL: &str = "net/minecraft/world/item/component/CookingFuel";
        type Made<'l> = jni::errors::Result<JObject<'l>>;

        fn from_key<'l>(env: &mut JNIEnv<'l>, key: &JObject) -> Made<'l> {
            let args = [JValue::Object(key)];
            env.call_static_method(FLOATS, "fromKey", format!("({KEY})L{FLOATS};"), &args)
                .and_then(|v| v.l())
        }
        fn reference<'l>(env: &mut JNIEnv<'l>, owner: &str, key: &JObject) -> Made<'l> {
            let args = [JValue::Object(key)];
            env.new_object(format!("{owner}$Reference"), format!("({KEY})V"), &args)
        }
        fn constant<'l>(env: &mut JNIEnv<'l>, ticks: i32) -> Made<'l> {
            env.new_object(format!("{INTS}$Constant"), "(I)V", &[JValue::Int(ticks)])
        }
        fn fuel<'l>(env: &mut JNIEnv<'l>, time: &JObject, speed: &JObject) -> Made<'l> {
            let args = [JValue::Object(time), JValue::Object(speed)];
            env.new_object(FUEL, format!("(L{INTS};L{FLOATS};)V"), &args)
        }
        fn read<'l>(env: &mut JNIEnv<'l>, object: &JObject, name: &str, ty: &str) -> JObject<'l> {
            env.call_method(object, name, format!("(){ty}"), &[])
                .unwrap()
                .l()
                .unwrap()
        }
        fn count() -> usize {
            with(|state| state.unknown_count())
        }
        /// One more counted call than `before`. A counted constructor may leave its object, with no
        /// field set; a counted `fromKey` has no answer.
        fn assert_counted(env: &mut JNIEnv, before: usize, made: Made, what: &str) {
            if made.is_err() {
                let _ = crate::java_error(env);
            }
            assert_eq!(count(), before + 1, "{what}");
        }
        fn mixin_on(env: &mut JNIEnv, target: &str) {
            let name = env.new_string(target).unwrap();
            env.call_static_method(
                "decaf/rt/GameMixins",
                "markTargeted",
                "(Ljava/lang/String;)V",
                &[JValue::Object(&name)],
            )
            .unwrap();
        }
        fn no_mixins(env: &mut JNIEnv) {
            let none = env
                .call_static_method("java/util/Set", "of", "()Ljava/util/Set;", &[])
                .unwrap()
                .l()
                .unwrap();
            env.call_static_method(
                "decaf/rt/GameMixins",
                "settle",
                "(Ljava/util/Set;Ljava/util/Set;)V",
                &[JValue::Object(&none), JValue::Object(&none)],
            )
            .unwrap();
        }

        let dir = PathBuf::from(std::env::var_os("DECAF_MODMETA_SHIMS").unwrap());
        let Some((vm, out)) = bridge_fixture_with_shims("cooking_fuel_records", Some(&dir)) else {
            return;
        };
        let mut attachment = vm.attach().unwrap();
        // SAFETY: JNI references stay within the attachment.
        let mut env = unsafe { attachment.raw_env() };
        crate::sandbox::register(&mut env).unwrap();
        super::super::scope(&mut env, |env| {
            let facts = Facts::read(dir.join("facts.txt").to_str().unwrap())?;
            let _session = install(State::try_new(StdHost::with_counted_history(), facts)?);
            let key = env
                .call_static_method(
                    "net/minecraft/world/level/storage/loot/providers/number/floats/ContextFloatProviders",
                    "$decaf$get$COOKING_DEFAULT_SPEED_MULTIPLIER",
                    format!("(){KEY}"),
                    &[],
                )
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            assert!(!is_placeholder(env, &key));

            let time = constant(env, 300).map_err(|_| crate::java_error(env))?;
            let value = env.call_method(&time, "value", "()I", &[]).unwrap();
            assert_eq!(value.i().unwrap(), 300);
            let speed = from_key(env, &key).map_err(|_| crate::java_error(env))?;
            let other = from_key(env, &key).map_err(|_| crate::java_error(env))?;
            assert!(!env.is_same_object(&speed, &other).unwrap());
            for object in [&speed, &other] {
                assert!(
                    env.is_instance_of(object, format!("{FLOATS}$Reference"))
                        .unwrap()
                );
                let held = read(env, object, "key", KEY);
                assert!(env.is_same_object(&held, &key).unwrap());
            }
            let made = fuel(env, &time, &speed).map_err(|_| crate::java_error(env))?;
            for (name, ty, want) in [
                ("burnTime", INTS, &time),
                ("speedMultiplier", FLOATS, &speed),
            ] {
                let held = read(env, &made, name, &format!("L{ty};"));
                assert!(env.is_same_object(&held, want).unwrap(), "{name}");
            }
            // No constructor here checks for null.
            let null = JObject::null();
            let empty = from_key(env, &null).map_err(|_| crate::java_error(env))?;
            assert!(!empty.is_null() && read(env, &empty, "key", KEY).is_null());
            let bare = fuel(env, &null, &null).map_err(|_| crate::java_error(env))?;
            assert!(read(env, &bare, "burnTime", &format!("L{INTS};")).is_null());
            assert_eq!(count(), 0);

            // Left with the host.
            let args = [JValue::Object(&key), JValue::Object(&key)];
            let two_keys = env.new_object(FUEL, format!("({KEY}{KEY})V"), &args);
            assert_counted(env, 0, two_keys, "two-key constructor");
            let unread = reference(env, INTS, &key);
            assert_counted(env, 1, unread, "int reference");

            // A placeholder key never lands in a record: here, the key of a reference whose class
            // a Mixin targets.
            let target = format!("{FLOATS}$Reference");
            mixin_on(env, &target);
            let unknown = read(env, &speed, "key", KEY);
            assert!(is_placeholder(env, &unknown));
            assert_eq!(count(), 3);
            no_mixins(env);
            assert!(from_key(env, &unknown).is_err());
            let _ = crate::java_error(env);

            // A selected Mixin on one class counts what that class answers, and nothing else.
            type Call = for<'a, 'l> fn(&mut JNIEnv<'l>, [&JObject<'a>; 3]) -> Made<'l>;
            let calls: [(&str, Call); 4] = [
                ("fromKey", |env, [key, ..]| from_key(env, key)),
                ("Reference", |env, [key, ..]| reference(env, FLOATS, key)),
                ("Constant", |env, _| constant(env, 7)),
                ("CookingFuel", |env, [_, time, speed]| fuel(env, time, speed)),
            ];
            let mixins: [(String, &[&str]); 5] = [
                (FLOATS.to_owned(), &["fromKey"]),
                (format!("{FLOATS}$Reference"), &["fromKey", "Reference"]),
                (format!("{INTS}$Constant"), &["Constant"]),
                (FUEL.to_owned(), &["CookingFuel"]),
                ("net/minecraft/world/item/Item".to_owned(), &[]),
            ];
            for (target, counted) in mixins {
                mixin_on(env, &target);
                for (call, run) in calls {
                    let before = count();
                    let made = run(env, [&key, &time, &speed]);
                    let what = format!("{call} with a Mixin on {target}");
                    if counted.contains(&call) {
                        assert_counted(env, before, made, &what);
                    } else {
                        let object = made.map_err(|_| crate::java_error(env))?;
                        assert!(!is_placeholder(env, &object), "{what}");
                        assert_eq!(count(), before, "{what}");
                    }
                }
                no_mixins(env);
            }
            Ok(())
        })
        .unwrap();
        attachment.detach().unwrap();
        // SAFETY: session closed and owner detached.
        unsafe { vm.destroy() }.unwrap();
        std::fs::remove_dir_all(out).unwrap();
    }

    /// Wave 1220 P4 (`entity_data.rs`): `defineId` from a class's own code numbers its pool as
    /// 26.3's `ClassTreeIdRegistry` does, stores past 254 before throwing, and hands back a real
    /// `EntityDataAccessor` that holds the exact serializer object (a mod's own, or a vanilla
    /// constant's carrier). A call from another class is left to the host, and the pool it
    /// touched is not answered again.
    #[test]
    #[ignore = "requires pinned Fabric DECAF_MODMETA_SHIMS and DECAF_SCAN_LIBS_CP"]
    fn w1220_entity_data_accessor_identity() {
        let dir = PathBuf::from(std::env::var_os("DECAF_MODMETA_SHIMS").unwrap());
        let Some((vm, out)) =
            bridge_fixture_with_shims("w1220_entity_data_accessor_identity", Some(&dir))
        else {
            return;
        };
        let mut attachment = vm.attach().unwrap();
        // SAFETY: JNI references stay within the attachment.
        let mut env = unsafe { attachment.raw_env() };
        crate::sandbox::register(&mut env).unwrap();
        super::super::scope(&mut env, |env| {
            let facts = Facts::read(dir.join("facts.txt").to_str().unwrap())?;
            let _session = install(State::try_new(StdHost::with_counted_history(), facts)?);
            let ser = "net/minecraft/network/syncher/EntityDataSerializer";
            let acc = "net/minecraft/network/syncher/EntityDataAccessor";
            let base = "fixture/entitydata/EntityDataProbe$Base";
            let child = "fixture/entitydata/EntityDataProbe$Child";
            let plain = env
                .new_object("fixture/entitydata/EntityDataProbe$Plain", "()V", &[])
                .map_err(|_| crate::java_error(env))?;
            let int = env
                .call_static_method(
                    "net/minecraft/network/syncher/EntityDataSerializers",
                    "$decaf$get$INT",
                    format!("()L{ser};"),
                    &[],
                )
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            fn define<'l>(
                env: &mut JNIEnv<'l>,
                class: &str,
                method: &str,
                serializer: &JObject,
            ) -> jni::errors::Result<JObject<'l>> {
                let ser = "net/minecraft/network/syncher/EntityDataSerializer";
                let acc = "net/minecraft/network/syncher/EntityDataAccessor";
                env.call_static_method(class, method, format!("(L{ser};)L{acc};"), &[JValue::Object(serializer)])
                    .and_then(|v| v.l())
            }
            fn id_of(env: &mut JNIEnv, accessor: &JObject) -> i32 {
                env.call_method(accessor, "id", "()I", &[]).unwrap().i().unwrap()
            }
            let mut accessors = Vec::new();
            for (class, serializer, want) in [(base, &plain, 0), (base, &int, 1), (child, &plain, 2), (child, &int, 3)] {
                let accessor = define(env, class, "define", serializer).map_err(|_| crate::java_error(env))?;
                assert!(!is_placeholder(env, &accessor));
                assert_eq!(id_of(env, &accessor), want);
                let held = env.call_method(&accessor, "serializer", format!("()L{ser};"), &[]).unwrap().l().unwrap();
                assert!(env.is_same_object(&held, serializer).unwrap());
                assert_eq!(env.call_method(&accessor, "hashCode", "()I", &[]).unwrap().i().unwrap(), want);
                accessors.push(accessor);
            }
            fn equals(env: &mut JNIEnv, a: &JObject, b: &JObject) -> bool {
                env.call_method(a, "equals", "(Ljava/lang/Object;)Z", &[JValue::Object(b)]).unwrap().z().unwrap()
            }
            let direct = env
                .new_object(acc, format!("(IL{ser};)V"), &[JValue::Int(0), JValue::Object(&int)])
                .map_err(|_| crate::java_error(env))?;
            assert!(equals(env, &accessors[0], &direct));
            assert!(!equals(env, &accessors[0], &accessors[1]));
            assert!(!equals(env, &accessors[0], &JObject::null()));
            assert!(!equals(env, &accessors[0], &plain));
            assert!(equals(env, &accessors[1], &accessors[1]));
            with(|s| assert_eq!(s.unknown_count(), 0));
            // ClassTreeIdRegistry stores the id before defineId checks it.
            for want in 4..=254 {
                let accessor = define(env, child, "define", &plain).map_err(|_| crate::java_error(env))?;
                assert_eq!(id_of(env, &accessor), want);
            }
            for too_big in [255, 256] {
                assert!(define(env, child, "define", &plain).is_err());
                assert_eq!(
                    crate::java_error(env),
                    format!("java.lang.IllegalArgumentException: Data value id is too big with {too_big}! (Max is 254)")
                );
            }
            // Base's pool from Child's code: not this model's, and Base's pool (and Child's) is
            // never answered again.
            let before = with(|s| s.unknown_count());
            for (class, method) in [(child, "foreign"), (base, "define"), (child, "define")] {
                let answer = define(env, class, method, &plain);
                let answered = answer.as_ref().is_ok_and(|a| !is_placeholder(env, a));
                if answer.is_err() {
                    let _ = crate::java_error(env);
                }
                assert!(!answered, "{class}#{method}");
            }
            // Each decline is counted where it is made (review P2-1), not left to the host's
            // uncounted `define_id` and an encoding refusal.
            with(|s| assert!(s.unknown_count() >= before + 3, "{} < {before} + 3", s.unknown_count()));
            fn mark(env: &mut JNIEnv, class: &str) {
                let target = env.new_string(class).unwrap();
                env.call_static_method(
                    "decaf/rt/GameMixins",
                    "markTargeted",
                    "(Ljava/lang/String;)V",
                    &[JValue::Object(&target)],
                )
                .unwrap();
            }
            // Fabric API's EntityDataSerializersMixin hooks only that class's <clinit> and
            // registerSerializer, which defineId never reaches: still answered.
            let other = "fixture/entitydata/EntityDataProbe$Other";
            mark(env, "net.minecraft.network.syncher.EntityDataSerializers");
            let before = with(|s| s.unknown_count() + s.refusals.len());
            let accessor = define(env, other, "define", &int).map_err(|_| crate::java_error(env))?;
            assert!(!is_placeholder(env, &accessor));
            assert_eq!(id_of(env, &accessor), 0);
            with(|s| assert_eq!(s.unknown_count() + s.refusals.len(), before));
            // `forValueType` is the interface's own lambda, and a serializer like any other. A null
            // codec is stored, as in the game.
            fn value_type<'l>(env: &mut JNIEnv<'l>) -> jni::errors::Result<JObject<'l>> {
                env.call_static_method(
                    "net/minecraft/network/syncher/EntityDataSerializer",
                    "forValueType",
                    "(Lnet/minecraft/network/codec/StreamCodec;)Lnet/minecraft/network/syncher/EntityDataSerializer;",
                    &[JValue::Object(&JObject::null())],
                )
                .and_then(|v| v.l())
            }
            fn copy_of<'l>(
                env: &mut JNIEnv<'l>,
                serializer: &JObject,
                value: &JObject,
            ) -> jni::errors::Result<JObject<'l>> {
                env.call_method(
                    serializer,
                    "copy",
                    "(Ljava/lang/Object;)Ljava/lang/Object;",
                    &[JValue::Object(value)],
                )
                .and_then(|v| v.l())
            }
            let text = env.new_string("value").unwrap();
            let made = value_type(env).map_err(|_| crate::java_error(env))?;
            assert!(!is_placeholder(env, &made));
            assert!(
                env.is_instance_of(
                    &made,
                    "net/minecraft/network/syncher/EntityDataSerializer$ForValueType"
                )
                .unwrap()
            );
            let next = value_type(env).map_err(|_| crate::java_error(env))?;
            assert!(!env.is_same_object(&made, &next).unwrap());
            let codec = env
                .call_method(&made, "codec", "()Lnet/minecraft/network/codec/StreamCodec;", &[])
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            assert!(codec.is_null());
            let copied = copy_of(env, &made, &text).map_err(|_| crate::java_error(env))?;
            assert!(env.is_same_object(&copied, &text).unwrap());
            let accessor = define(env, other, "define", &made).map_err(|_| crate::java_error(env))?;
            assert_eq!(id_of(env, &accessor), 1);
            let held = env
                .call_method(&accessor, "serializer", format!("()L{ser};"), &[])
                .unwrap()
                .l()
                .unwrap();
            assert!(env.is_same_object(&held, &made).unwrap());
            with(|s| assert_eq!(s.unknown_count() + s.refusals.len(), before));
            // A mixin on the serializer's own class could change its createAccessor: counted,
            // and Other's pool is unknown from then on.
            let marked = env
                .new_object("fixture/entitydata/EntityDataProbe$Marked", "()V", &[])
                .map_err(|_| crate::java_error(env))?;
            mark(env, "fixture.entitydata.EntityDataProbe$Marked");
            for serializer in [&marked, &plain] {
                let answer = define(env, other, "define", serializer);
                let answered = answer.as_ref().is_ok_and(|a| !is_placeholder(env, a));
                if answer.is_err() {
                    let _ = crate::java_error(env);
                }
                assert!(!answered);
            }
            with(|s| assert!(s.unknown_count() + s.refusals.len() > before));
            // A selected game-target mixin on EntityDataAccessor: its accessors go to the host.
            mark(env, "net.minecraft.network.syncher.EntityDataAccessor");
            let before = with(|s| s.unknown_count() + s.refusals.len());
            let _ = env.call_method(&accessors[0], "id", "()I", &[]);
            if env.exception_check().unwrap() {
                let _ = crate::java_error(env);
            }
            with(|s| assert!(s.unknown_count() + s.refusals.len() > before));
            // One on the interface `forValueType` implements could change `copy`: the factory and
            // the lambda made before count.
            mark(env, "net.minecraft.network.syncher.EntityDataSerializer$ForValueType");
            let before = with(|s| s.unknown_count());
            let answer = value_type(env);
            let answered = answer.as_ref().is_ok_and(|a| !is_placeholder(env, a));
            if answer.is_err() {
                let _ = crate::java_error(env);
            }
            assert!(!answered);
            with(|s| assert!(s.unknown_count() > before));
            let before = with(|s| s.unknown_count() + s.refusals.len());
            let answer = copy_of(env, &made, &text);
            let answered = answer
                .as_ref()
                .is_ok_and(|a| env.is_same_object(a, &text).unwrap());
            if answer.is_err() {
                let _ = crate::java_error(env);
            }
            assert!(!answered);
            with(|s| assert!(s.unknown_count() + s.refusals.len() > before));
            Ok(())
        })
        .unwrap();
        attachment.detach().unwrap();
        // SAFETY: session closed and owner detached.
        unsafe { vm.destroy() }.unwrap();
        std::fs::remove_dir_all(out).unwrap();
    }

    /// Wave 1220 P4 review P1-2 (the reviewer's test): `defineId(Iface.class, s)` for an interface
    /// holder. The real 26.3 `ClassTreeIdRegistry.define` (JDK 25 run) throws
    /// `NullPointerException: Cannot invoke "java.lang.Class.getSuperclass()" because
    /// "superclass" is null` and stores no id. Answering an accessor is a wrong answer; a refusal,
    /// a count or that exact exception would all be honest.
    #[test]
    #[ignore = "requires pinned Fabric DECAF_MODMETA_SHIMS and DECAF_SCAN_LIBS_CP"]
    fn review_w1220_p4_define_id_on_an_interface_is_not_answered() {
        let dir = PathBuf::from(std::env::var_os("DECAF_MODMETA_SHIMS").unwrap());
        let Some((vm, out)) = bridge_fixture_with_shims(
            "review_w1220_p4_define_id_on_an_interface_is_not_answered",
            Some(&dir),
        ) else {
            return;
        };
        let mut attachment = vm.attach().unwrap();
        // SAFETY: JNI references stay within the attachment.
        let mut env = unsafe { attachment.raw_env() };
        crate::sandbox::register(&mut env).unwrap();
        super::super::scope(&mut env, |env| {
            let facts = Facts::read(dir.join("facts.txt").to_str().unwrap())?;
            let _session = install(State::try_new(StdHost::with_counted_history(), facts)?);
            let ser = "net/minecraft/network/syncher/EntityDataSerializer";
            let acc = "net/minecraft/network/syncher/EntityDataAccessor";
            let plain = env
                .new_object("fixture/entitydata/EntityDataProbe$Plain", "()V", &[])
                .map_err(|_| crate::java_error(env))?;
            let answer = env
                .call_static_method(
                    "fixture/entitydata/EntityDataProbe$Iface",
                    "define",
                    format!("(L{ser};)L{acc};"),
                    &[JValue::Object(&plain)],
                )
                .and_then(|v| v.l());
            let answered = match &answer {
                Ok(accessor) => !is_placeholder(env, accessor),
                Err(_) => {
                    let error = crate::java_error(env);
                    eprintln!("review: interface defineId threw {error}");
                    false
                }
            };
            if let Ok(accessor) = &answer
                && answered
            {
                let id = env
                    .call_method(accessor, "id", "()I", &[])
                    .unwrap()
                    .i()
                    .unwrap();
                eprintln!("review: interface defineId answered id {id}");
            }
            assert!(
                !answered,
                "26.3 throws NullPointerException for an interface holder"
            );
            Ok(())
        })
        .unwrap();
        attachment.detach().unwrap();
        // SAFETY: session closed and owner detached.
        unsafe { vm.destroy() }.unwrap();
        std::fs::remove_dir_all(out).unwrap();
    }

    /// Wave 1220 P9: `VoxelShape.forAllBoxes` on a host shape hands the mod's consumer the
    /// boxes real 26.3 gives, in its order, through the JVM's own dispatch, and a consumer
    /// exception ends the loop and reaches the caller unchanged. Expected boxes: real 26.3 on
    /// JDK 25 (`horizon-native-java/tests/fixtures/voxel_shapes`) for
    /// `Shapes.or(box(0,0,0,1,.5,1), box(.25,.5,.25,.75,1,.75))`, two boxes in that order.
    #[test]
    #[ignore = "requires pinned Fabric DECAF_MODMETA_SHIMS and DECAF_SCAN_LIBS_CP"]
    fn voxel_shape_for_all_boxes() {
        let dir = PathBuf::from(std::env::var_os("DECAF_MODMETA_SHIMS").unwrap());
        let Some((vm, out)) = bridge_fixture_with_shims("voxel_shape_for_all_boxes", Some(&dir))
        else {
            return;
        };
        let mut attachment = vm.attach().unwrap();
        // SAFETY: JNI references stay within the attachment.
        let mut env = unsafe { attachment.raw_env() };
        crate::sandbox::register(&mut env).unwrap();
        super::super::scope(&mut env, |env| {
            let facts = Facts::read(dir.join("facts.txt").to_str().unwrap())?;
            let _session = install(State::try_new(StdHost::with_counted_history(), facts)?);
            let shapes = "net/minecraft/world/phys/shapes/Shapes";
            let shape = "Lnet/minecraft/world/phys/shapes/VoxelShape;";
            fn boxed<'l>(env: &mut JNIEnv<'l>, b: [f64; 6]) -> Result<JObject<'l>, String> {
                env.call_static_method(
                    "net/minecraft/world/phys/shapes/Shapes",
                    "box",
                    "(DDDDDD)Lnet/minecraft/world/phys/shapes/VoxelShape;",
                    &b.map(JValue::Double),
                )
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))
            }
            let base = boxed(env, [0.0, 0.0, 0.0, 1.0, 0.5, 1.0])?;
            let post = boxed(env, [0.25, 0.5, 0.25, 0.75, 1.0, 0.75])?;
            let both = env
                .call_static_method(
                    shapes,
                    "or",
                    format!("({shape}{shape}){shape}"),
                    &[JValue::Object(&base), JValue::Object(&post)],
                )
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            assert!(!is_placeholder(env, &both));
            fn collect<'l>(env: &mut JNIEnv<'l>, stop: i32) -> Result<JObject<'l>, String> {
                env.new_object("BoxCollector", "(I)V", &[JValue::Int(stop)])
                    .map_err(|_| crate::java_error(env))
            }
            fn flat(env: &mut JNIEnv, c: &JObject) -> Vec<f64> {
                let array = env
                    .call_method(c, "flat", "()[D", &[])
                    .unwrap()
                    .l()
                    .unwrap();
                let array = JDoubleArray::from(array);
                let mut out = vec![0.0; env.get_array_length(&array).unwrap() as usize];
                env.get_double_array_region(&array, 0, &mut out).unwrap();
                out
            }
            let all = collect(env, -1)?;
            env.call_method(
                &both,
                "forAllBoxes",
                "(Lnet/minecraft/world/phys/shapes/Shapes$DoubleLineConsumer;)V",
                &[JValue::Object(&all)],
            )
            .map_err(|_| crate::java_error(env))?;
            let want: [f64; 12] = [
                0.0, 0.0, 0.0, 1.0, 0.5, 1.0, //
                0.25, 0.5, 0.25, 0.75, 1.0, 0.75,
            ];
            let got = flat(env, &all);
            assert_eq!(
                got.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
                want.iter().map(|v| v.to_bits()).collect::<Vec<_>>()
            );
            // The consumer's exception ends the loop after the first box.
            let stop = collect(env, 1)?;
            let thrown = env.call_method(
                &both,
                "forAllBoxes",
                "(Lnet/minecraft/world/phys/shapes/Shapes$DoubleLineConsumer;)V",
                &[JValue::Object(&stop)],
            );
            assert!(thrown.is_err() && env.exception_check().unwrap());
            let exception = env.exception_occurred().unwrap();
            env.exception_clear().unwrap();
            assert!(
                env.is_instance_of(&exception, "java/lang/IllegalStateException")
                    .unwrap()
            );
            let message = env
                .call_method(&exception, "getMessage", "()Ljava/lang/String;", &[])
                .unwrap()
                .l()
                .unwrap();
            let message: String = env.get_string(&JString::from(message)).unwrap().into();
            assert_eq!(message, "stop at 1");
            assert_eq!(flat(env, &stop), want[..6].to_vec());
            with(|s| assert_eq!(s.unknown_count(), 0));
            Ok(())
        })
        .unwrap();
        attachment.detach().unwrap();
        // SAFETY: session closed and owner detached.
        unsafe { vm.destroy() }.unwrap();
        std::fs::remove_dir_all(out).unwrap();
    }

    #[test]
    #[ignore = "requires pinned Fabric DECAF_MODMETA_SHIMS and DECAF_SCAN_LIBS_CP"]
    fn copper_record_initializer_identity() {
        let dir = PathBuf::from(std::env::var_os("DECAF_MODMETA_SHIMS").unwrap());
        let Some((vm, out)) =
            bridge_fixture_with_shims("copper_record_initializer_identity", Some(&dir))
        else {
            return;
        };
        let mut attachment = vm.attach().unwrap();
        // SAFETY: JNI references stay within the attachment.
        let mut env = unsafe { attachment.raw_env() };
        crate::sandbox::register(&mut env).unwrap();
        super::super::scope(&mut env, |env| {
            let facts = Facts::read(dir.join("facts.txt").to_str().unwrap())?;
            let _session = install(State::try_new(StdHost::with_counted_history(), facts)?);

            let blocks = "net/minecraft/world/level/block/Blocks";
            let pair = "net/minecraft/world/level/block/WeatheringCopperCollection";
            let group = "net/minecraft/world/level/block/WeatheringCopperCollection$ByState";
            let mut read = || {
                env.call_static_method(
                    blocks,
                    "$decaf$get$COPPER_CHEST",
                    format!("()L{pair};"),
                    &[],
                )
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))
            };
            let first = read()?;
            let second = read()?;
            assert!(!is_placeholder(env, &first));
            assert!(env.is_same_object(&first, &second).unwrap());
            let registry = env
                .call_static_method(
                    "net/minecraft/core/registries/BuiltInRegistries",
                    "$decaf$get$BLOCK",
                    "()Lnet/minecraft/core/DefaultedRegistry;",
                    &[],
                )
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            let mut all = Vec::new();
            for (access, prefix) in [("weathering", ""), ("waxed", "waxed_")] {
                let mut get = || {
                    env.call_method(&first, access, format!("()L{group};"), &[])
                        .and_then(|v| v.l())
                        .map_err(|_| crate::java_error(env))
                };
                let by = get()?;
                let repeat = get()?;
                assert!(env.is_same_object(&by, &repeat).unwrap());
                for (name, step) in [
                    ("unaffected", ""),
                    ("exposed", "exposed_"),
                    ("weathered", "weathered_"),
                    ("oxidized", "oxidized_"),
                ] {
                    let value = env
                        .call_method(&by, name, "()Ljava/lang/Object;", &[])
                        .and_then(|v| v.l())
                        .map_err(|_| crate::java_error(env))?;
                    assert!(!value.is_null() && !is_placeholder(env, &value));
                    let expected_class = env
                        .find_class(if prefix.is_empty() {
                            "net/minecraft/world/level/block/WeatheringCopperChestBlock"
                        } else {
                            "net/minecraft/world/level/block/CopperChestBlock"
                        })
                        .unwrap();
                    let actual_class = env.get_object_class(&value).unwrap();
                    assert!(env.is_same_object(&actual_class, &expected_class).unwrap());
                    let id = with(|state| state.backend.host().invoke(
                        &route("net/minecraft/resources/Identifier","fromNamespaceAndPath","(Ljava/lang/String;Ljava/lang/String;)Lnet/minecraft/resources/Identifier;",RouteKind::Static).member,
                        &[Value::Ref(Some("minecraft".into())),Value::Ref(Some(format!("{prefix}{step}copper_chest")))]
                    ).unwrap());
                    let id=super::super::java_for_or_why(env,id,"Lnet/minecraft/resources/Identifier;")?;
                    let registered = env
                        .call_method(
                            &registry,
                            "getValue",
                            "(Lnet/minecraft/resources/Identifier;)Ljava/lang/Object;",
                            &[JValue::Object(&id)],
                        )
                        .and_then(|v| v.l())
                        .map_err(|_| crate::java_error(env))?;
                    assert!(env.is_same_object(&value, &registered).unwrap());
                    assert!(
                        all.iter()
                            .all(|other: &JObject| !env.is_same_object(&value, other).unwrap())
                    );
                    all.push(value);
                }
            }
            with(|s| assert_eq!(s.unknown_count(), 0));
            Ok(())
        })
        .unwrap();
        attachment.detach().unwrap();
        // SAFETY: session closed and owner detached.
        unsafe { vm.destroy() }.unwrap();
        std::fs::remove_dir_all(out).unwrap();
    }

    /// Lootr's `(BrushableBlock) Blocks.SUSPICIOUS_SAND` and `SUSPICIOUS_GRAVEL`: each is one pinned
    /// object of the exact class, the registry's own, and its getters hand out the `SoundEvents`
    /// object both sounds were built with. Every other block, and both of these before the launch's
    /// Mixins are read, keeps the carrier whose cast is counted and refused.
    #[test]
    #[ignore = "requires pinned Fabric DECAF_MODMETA_SHIMS and DECAF_SCAN_LIBS_CP"]
    fn brushable_block_static_identity() {
        const BRUSHABLE: &str = "net/minecraft/world/level/block/BrushableBlock";
        const SOUND: &str = "Lnet/minecraft/sounds/SoundEvent;";
        const CARRIER: &str = "decaf/rt/UnknownClassCarrier";

        fn read<'l>(env: &mut JNIEnv<'l>, owner: &str, field: &str, ty: &str) -> JObject<'l> {
            env.call_static_method(owner, format!("$decaf$get${field}"), format!("(){ty}"), &[])
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))
                .unwrap()
        }
        fn block<'l>(env: &mut JNIEnv<'l>, field: &str) -> JObject<'l> {
            read(
                env,
                "net/minecraft/world/level/block/Blocks",
                field,
                "Lnet/minecraft/world/level/block/Block;",
            )
        }
        /// What a rewritten `checkcast BrushableBlock` runs before the JVM's own.
        fn cast(env: &mut JNIEnv, object: &JObject) -> Result<(), String> {
            let target = env.new_string(BRUSHABLE).unwrap();
            env.call_static_method(
                "decaf/rt/Carriers",
                "checkCast",
                "(Ljava/lang/Object;Ljava/lang/String;)Ljava/lang/Object;",
                &[JValue::Object(object), JValue::Object(&target)],
            )
            .map(|_| ())
            .map_err(|_| crate::java_error(env))
        }
        fn guarded(env: &mut JNIEnv, field: &str) {
            let object = block(env, field);
            assert!(env.is_instance_of(&object, CARRIER).unwrap(), "{field}");
            let before = with(|s| s.unknown_count());
            let why = cast(env, &object).unwrap_err();
            assert!(why.contains("BrushableBlock#<checkcast>"), "{field}: {why}");
            assert_eq!(with(|s| s.unknown_count()), before + 1, "{field}");
        }

        let dir = PathBuf::from(std::env::var_os("DECAF_MODMETA_SHIMS").unwrap());
        let Some((vm, out)) =
            bridge_fixture_with_shims("brushable_block_static_identity", Some(&dir))
        else {
            return;
        };
        let mut attachment = vm.attach().unwrap();
        // SAFETY: all JNI references stay within this attachment.
        let mut env = unsafe { attachment.raw_env() };
        crate::sandbox::register(&mut env).unwrap();
        super::super::scope(&mut env, |env| {
            let facts = Facts::read(dir.join("facts.txt").to_str().unwrap())?;
            let _session = install(State::try_new(StdHost::with_counted_history(), facts)?);
            let registry = read(
                env,
                "net/minecraft/core/registries/BuiltInRegistries",
                "BLOCK",
                "Lnet/minecraft/core/DefaultedRegistry;",
            );
            let class = env.find_class(BRUSHABLE).unwrap();
            let mut sounds = Vec::new();
            for (field, id, sound) in [
                ("SUSPICIOUS_SAND", "suspicious_sand", "BRUSH_SAND"),
                ("SUSPICIOUS_GRAVEL", "suspicious_gravel", "BRUSH_GRAVEL"),
            ] {
                let first = block(env, field);
                let again = block(env, field);
                assert!(!is_placeholder(env, &first), "{field}");
                assert!(env.is_same_object(&first, &again).unwrap(), "{field}");
                let actual = env.get_object_class(&first).unwrap();
                assert!(env.is_same_object(&actual, &class).unwrap(), "{field}");
                cast(env, &first)?;
                let id = Value::Host(HostRef::new(
                    HostKind::Identifier,
                    format!("minecraft:{id}"),
                ));
                let id =
                    super::super::java_for_or_why(env, id, "Lnet/minecraft/resources/Identifier;")?;
                let registered = env
                    .call_method(
                        &registry,
                        "getValue",
                        "(Lnet/minecraft/resources/Identifier;)Ljava/lang/Object;",
                        &[JValue::Object(&id)],
                    )
                    .and_then(|v| v.l())
                    .map_err(|_| crate::java_error(env))?;
                assert!(env.is_same_object(&first, &registered).unwrap(), "{field}");
                with(|s| {
                    let value = s
                        .decode_value(env, &first, "Ljava/lang/Object;")
                        .ok()
                        .unwrap();
                    let handle = s.handles.id(&value).unwrap();
                    assert!(s.session_pins.contains_key(&handle), "{field}");
                });
                let expected = read(env, "net/minecraft/sounds/SoundEvents", sound, SOUND);
                let completed = read(
                    env,
                    "net/minecraft/sounds/SoundEvents",
                    &format!("{sound}_COMPLETED"),
                    SOUND,
                );
                assert!(!env.is_same_object(&expected, &completed).unwrap());
                for getter in ["getBrushSound", "getBrushCompletedSound"] {
                    let answer = env
                        .call_method(&first, getter, format!("(){SOUND}"), &[])
                        .and_then(|v| v.l())
                        .map_err(|_| crate::java_error(env))?;
                    assert!(!answer.is_null() && !is_placeholder(env, &answer));
                    assert!(
                        env.is_same_object(&answer, &expected).unwrap(),
                        "{field} {getter}"
                    );
                }
                sounds.push(expected);
            }
            assert!(!env.is_same_object(&sounds[0], &sounds[1]).unwrap());
            with(|s| assert_eq!(s.unknown_count(), 0));
            guarded(env, "SAND");
            Ok(())
        })
        .unwrap();
        super::super::scope(&mut env, |env| {
            let facts = Facts::read(dir.join("facts.txt").to_str().unwrap())?;
            let _session = install(State::try_new(StdHost::with_counted_history(), facts)?);
            with(|s| {
                s.backend
                    .host()
                    .install_game_mixins(horizon_native_java::GameMixins::Pending);
            });
            for field in ["SUSPICIOUS_SAND", "SUSPICIOUS_GRAVEL"] {
                guarded(env, field);
            }
            Ok(())
        })
        .unwrap();
        attachment.detach().unwrap();
        // SAFETY: both sessions are closed and their owner is detached.
        unsafe { vm.destroy() }.unwrap();
        std::fs::remove_dir_all(out).unwrap();
    }

    /// w1220-p1: a `Blocks` ColorCollection static is one pinned JVM record of the registry's
    /// own blocks in record order. `pick` and `asList` answer as 26.3's bodies do (javap):
    /// `pick(dye)` is the dye's component, `asList()` a fresh Guava list in record order.
    #[test]
    #[ignore = "requires pinned Fabric DECAF_MODMETA_SHIMS and DECAF_SCAN_LIBS_CP"]
    fn block_color_collection_identity() {
        let dir = PathBuf::from(std::env::var_os("DECAF_MODMETA_SHIMS").unwrap());
        let Some((vm, out)) =
            bridge_fixture_with_shims("block_color_collection_identity", Some(&dir))
        else {
            return;
        };
        let mut attachment = vm.attach().unwrap();
        // SAFETY: JNI references stay within the attachment.
        let mut env = unsafe { attachment.raw_env() };
        crate::sandbox::register(&mut env).unwrap();
        super::super::scope(&mut env, |env| {
            let facts = Facts::read(dir.join("facts.txt").to_str().unwrap())?;
            let _session = install(State::try_new(StdHost::with_counted_history(), facts)?);
            let blocks = "net/minecraft/world/level/block/Blocks";
            let colors = "net/minecraft/world/level/block/ColorCollection";
            let dye = "net/minecraft/world/item/DyeColor";
            let mut read = |field: &str| {
                env.call_static_method(
                    blocks,
                    format!("$decaf$get${field}"),
                    format!("()L{colors};"),
                    &[],
                )
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))
            };
            let wool = read("WOOL")?;
            let again = read("WOOL")?;
            let glass = read("STAINED_GLASS")?;
            assert!(!is_placeholder(env, &wool) && !is_placeholder(env, &glass));
            assert!(env.is_same_object(&wool, &again).unwrap());
            assert!(!env.is_same_object(&wool, &glass).unwrap());
            let accessors = [
                ("white", "WHITE", "white"),
                ("orange", "ORANGE", "orange"),
                ("lightBlue", "LIGHT_BLUE", "light_blue"),
                ("red", "RED", "red"),
                ("black", "BLACK", "black"),
            ];
            let list = env
                .call_method(&wool, "asList", "()Ljava/util/List;", &[])
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            let list2 = env
                .call_method(&wool, "asList", "()Ljava/util/List;", &[])
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            assert!(
                !env.is_same_object(&list, &list2).unwrap(),
                "asList is fresh per call"
            );
            assert_eq!(
                env.call_method(&list, "size", "()I", &[])
                    .unwrap()
                    .i()
                    .unwrap(),
                16
            );
            let guava = env
                .find_class("com/google/common/collect/RegularImmutableList")
                .unwrap();
            let class = env.get_object_class(&list).unwrap();
            assert!(env.is_same_object(&class, &guava).unwrap());
            let mut seen: Vec<JObject> = Vec::new();
            for (accessor, constant, color) in accessors {
                let value = env
                    .call_method(&wool, accessor, "()Ljava/lang/Object;", &[])
                    .and_then(|v| v.l())
                    .map_err(|_| crate::java_error(env))?;
                assert!(!value.is_null() && !is_placeholder(env, &value));
                // The component is the registry's block at the captured id, one pinned object.
                // (26.3 has no per-colour `Blocks` field, so the host's vanilla block table,
                // built from those fields, cannot answer `BLOCK.getValue` for these ids: that
                // lookup stays counted and is not used here.)
                with(|s| {
                    let decoded = s.decode_value(env, &value, "Ljava/lang/Object;").unwrap();
                    assert_eq!(
                        decoded,
                        Value::Host(HostRef::new(
                            HostKind::GameRegistryObject,
                            format!("game/block/minecraft:{color}_wool")
                        )),
                        "{color}"
                    );
                    let id = s.handles.id(&decoded).unwrap();
                    assert!(s.session_pins.contains_key(&id), "{color}");
                });
                let constant = env
                    .get_static_field(dye, constant, format!("L{dye};"))
                    .and_then(|v| v.l())
                    .map_err(|_| crate::java_error(env))?;
                let picked = env
                    .call_method(
                        &wool,
                        "pick",
                        format!("(L{dye};)Ljava/lang/Object;"),
                        &[JValue::Object(&constant)],
                    )
                    .and_then(|v| v.l())
                    .map_err(|_| crate::java_error(env))?;
                assert!(env.is_same_object(&picked, &value).unwrap(), "pick {color}");
                let ordinal = env
                    .call_method(&constant, "ordinal", "()I", &[])
                    .unwrap()
                    .i()
                    .unwrap();
                let listed = env
                    .call_method(
                        &list,
                        "get",
                        "(I)Ljava/lang/Object;",
                        &[JValue::Int(ordinal)],
                    )
                    .and_then(|v| v.l())
                    .map_err(|_| crate::java_error(env))?;
                assert!(
                    env.is_same_object(&listed, &value).unwrap(),
                    "asList {color}"
                );
                assert!(
                    seen.iter()
                        .all(|other| !env.is_same_object(&value, other).unwrap())
                );
                seen.push(value);
            }
            // Another record's components are other blocks.
            let white_glass = env
                .call_method(&glass, "white", "()Ljava/lang/Object;", &[])
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            assert!(!env.is_same_object(&white_glass, &seen[0]).unwrap());
            with(|s| {
                assert_eq!(
                    s.decode_value(env, &white_glass, "Ljava/lang/Object;")
                        .unwrap(),
                    Value::Host(HostRef::new(
                        HostKind::GameRegistryObject,
                        "game/block/minecraft:white_stained_glass"
                    ))
                );
            });
            with(|s| assert_eq!(s.unknown_count(), 0));
            // A null dye is a NullPointerException in Java: refused, never guessed.
            assert!(
                env.call_method(
                    &wool,
                    "pick",
                    format!("(L{dye};)Ljava/lang/Object;"),
                    &[JValue::Object(&JObject::null())]
                )
                .is_err()
            );
            let error = crate::java_error(env);
            assert!(error.contains("null pick dye"), "{error}");
            Ok(())
        })
        .unwrap();
        attachment.detach().unwrap();
        // SAFETY: session closed and owner detached.
        unsafe { vm.destroy() }.unwrap();
        std::fs::remove_dir_all(out).unwrap();
    }

    /// Every `InteractionResult` constant crosses as its own record, one object per field, and
    /// a listener's answer is named from it. Two clicks on one block face are two hits while
    /// both live, and each hit answers one `BlockPos`.
    #[test]
    #[ignore = "requires pinned Fabric DECAF_MODMETA_SHIMS and DECAF_SCAN_LIBS_CP"]
    fn interaction_results_and_clicks_keep_identity() {
        let dir = PathBuf::from(std::env::var_os("DECAF_MODMETA_SHIMS").unwrap());
        let Some((vm, out)) =
            bridge_fixture_with_shims("interaction_results_and_clicks_keep_identity", Some(&dir))
        else {
            return;
        };
        let mut attachment = vm.attach().unwrap();
        // SAFETY: JNI references stay within the attachment.
        let mut env = unsafe { attachment.raw_env() };
        crate::sandbox::register(&mut env).unwrap();
        super::super::scope(&mut env, |env| {
            let facts = Facts::read(dir.join("facts.txt").to_str().unwrap())?;
            let _session = install(State::try_new(StdHost::with_counted_history(), facts)?);
            let owner = "net/minecraft/world/InteractionResult";
            let mut read = Vec::new();
            for (field, record, named) in [
                ("SUCCESS", "Success", Some("SUCCESS")),
                ("SUCCESS_SERVER", "Success", Some("SUCCESS_SERVER")),
                ("CONSUME", "Success", Some("CONSUME")),
                ("FAIL", "Fail", Some("FAIL")),
                ("PASS", "Pass", Some("PASS")),
                // A firing has no name for this one: it stays unread, and counted.
                ("TRY_WITH_EMPTY_HAND", "TryEmptyHandInteraction", None),
            ] {
                let get = |env: &mut JNIEnv| {
                    env.call_static_method(
                        owner,
                        format!("$decaf$get${field}"),
                        format!("()L{owner}${record};"),
                        &[],
                    )
                    .and_then(|v| v.l())
                    .and_then(|object| env.new_global_ref(object))
                    .map_err(|_| crate::java_error(env))
                };
                let (first, again) = (get(env)?, get(env)?);
                assert!(!is_placeholder(env, first.as_obj()), "{field}");
                assert!(env.is_same_object(&first, &again).unwrap(), "{field}");
                assert_eq!(
                    crate::embed::interaction_name(env, first.as_obj()),
                    named,
                    "{field}"
                );
                for other in &read {
                    assert!(!env.is_same_object(&first, other).unwrap(), "{field}");
                }
                read.push(first);
            }
            assert_eq!(crate::embed::interaction_name(env, &JObject::null()), None);

            let hit = "Lnet/minecraft/world/phys/BlockHitResult;";
            let click = || {
                Value::Host(HostRef::event_block_hit(
                    "game/block-hit/7,2,3/UP",
                    "block-pos/7,2,3",
                ))
            };
            let (one, two) = (click(), click());
            let first = super::super::java_for_or_why(env, one.clone(), hit)?;
            let again = super::super::java_for_or_why(env, one, hit)?;
            let next = super::super::java_for_or_why(env, two, hit)?;
            assert!(env.is_same_object(&first, &again).unwrap());
            assert!(!env.is_same_object(&first, &next).unwrap());
            let pos = |env: &mut JNIEnv, hit: &jni::objects::GlobalRef| {
                env.call_method(
                    hit.as_obj(),
                    "getBlockPos",
                    "()Lnet/minecraft/core/BlockPos;",
                    &[],
                )
                .and_then(|v| v.l())
                .and_then(|object| env.new_global_ref(object))
                .map_err(|_| crate::java_error(env))
            };
            let (a, b, c) = (pos(env, &first)?, pos(env, &first)?, pos(env, &next)?);
            assert!(env.is_same_object(&a, &b).unwrap());
            assert!(!env.is_same_object(&a, &c).unwrap());
            with(|s| assert_eq!(s.unknown_count(), 0));
            Ok(())
        })
        .unwrap();
        attachment.detach().unwrap();
        // SAFETY: session closed and owner detached.
        unsafe { vm.destroy() }.unwrap();
        std::fs::remove_dir_all(out).unwrap();
    }

    #[test]
    #[ignore = "requires pinned Fabric DECAF_MODMETA_SHIMS and DECAF_SCAN_LIBS_CP"]
    fn break_listeners_share_one_position() {
        use horizon_native_java::events::{EventContext, EventFiring, GameEvent, GameListener};
        const POS: &str = "Lnet/minecraft/core/BlockPos;";
        let dir = PathBuf::from(std::env::var_os("DECAF_MODMETA_SHIMS").unwrap());
        let Some((vm, out)) =
            bridge_fixture_with_shims("break_listeners_share_one_position", Some(&dir))
        else {
            return;
        };
        let mut attachment = vm.attach().unwrap();
        // SAFETY: JNI references stay within the attachment.
        let mut env = unsafe { attachment.raw_env() };
        crate::sandbox::register(&mut env).unwrap();
        super::super::scope(&mut env, |env| {
            let facts = Facts::read(dir.join("facts.txt").to_str().unwrap())?;
            let _session = install(State::try_new(StdHost::with_counted_history(), facts)?);
            // What `embed::run_listeners` does for one listener, up to the call itself.
            let hand = |env: &mut JNIEnv, firing: &mut EventFiring, at: usize| {
                let listener = GameListener::fabric_in_jvm(firing.event, Value::Int(0)).unwrap();
                let call = with(|s| listener.enter(firing, s.backend.host()));
                let call = call.unwrap().unwrap();
                let pos = super::super::java_for_or_why(env, call.arguments[at].clone(), POS);
                // The position is a server-event view. Exercise it while the listener is active.
                if let Ok(ref object) = pos {
                    let [x, y, z] = firing.context.pos.unwrap();
                    for (axis, want) in [("getX", x), ("getY", y), ("getZ", z)] {
                        let got = env
                            .call_method(object, axis, "()I", &[])
                            .map_err(|_| crate::java_error(env))?;
                        assert_eq!(got.i().unwrap(), want, "{:?} {axis}", firing.event);
                    }
                }
                with(|s| listener.leave(call, firing, s.backend.host()));
                pos
            };
            let state = |env: &mut JNIEnv, firing: &mut EventFiring| {
                let listener = GameListener::fabric_in_jvm(firing.event, Value::Int(0)).unwrap();
                let call = with(|s| listener.enter(firing, s.backend.host()))
                    .unwrap()
                    .unwrap();
                let value = super::super::java_for_or_why(
                    env,
                    call.arguments[3].clone(),
                    "Lnet/minecraft/world/level/block/state/BlockState;",
                );
                with(|s| listener.leave(call, firing, s.backend.host()));
                value
            };
            let context = EventContext {
                pos: Some([153, 200, 172]),
                block: Some("minecraft:iron_block".into()),
                ..EventContext::default()
            };
            let mut before = EventFiring::new(
                GameEvent::BlockBreakBefore,
                Default::default(),
                context.clone(),
            );
            let a = state(env, &mut before)?;
            let b = state(env, &mut before)?;
            assert!(!a.is_null() && !is_placeholder(env, &a));
            assert!(env.is_same_object(&a, &b).unwrap());
            let mut independent =
                EventFiring::new(GameEvent::BlockBreakBefore, Default::default(), context);
            let refused = state(env, &mut independent).unwrap_err();
            assert!(refused.contains("unresolved host identity"), "{refused}");
            // Use a separate id from the preceding id-only negative control.
            let mut known = EventContext {
                pos: Some([154, 200, 172]),
                block: Some("minecraft:gold_block".into()),
                break_snapshot: horizon_native_java::events::ClickedState::parse(
                    "minecraft:gold_block",
                ),
                ..EventContext::default()
            };
            let mut one = EventFiring::new(
                GameEvent::BlockBreakBefore,
                Default::default(),
                known.clone(),
            );
            known.pos = Some([155, 200, 172]);
            let mut two = EventFiring::new(GameEvent::BlockBreakBefore, Default::default(), known);
            let a = state(env, &mut one)?;
            let b = state(env, &mut two)?;
            assert!(!a.is_null() && !is_placeholder(env, &a));
            assert!(env.is_same_object(&a, &b).unwrap());
            // Two logs of one tree, with the first one's state still held, then a lying log.
            let log = |x: i32, axis: &str| {
                let snapshot = horizon_native_java::events::ClickedState::parse(&format!(
                    "minecraft:birch_log[axis={axis}]"
                ));
                let context = EventContext {
                    pos: Some([x, 71, 155]),
                    block: Some("minecraft:birch_log".into()),
                    break_snapshot: snapshot,
                    ..EventContext::default()
                };
                EventFiring::new(GameEvent::BlockBreakBefore, Default::default(), context)
            };
            let a = state(env, &mut log(156, "y"))?;
            let mut next = log(157, "y");
            for _listener in 0..3 {
                let b = state(env, &mut next)?;
                assert!(!b.is_null() && !is_placeholder(env, &b));
                assert!(env.is_same_object(&a, &b).unwrap());
            }
            let lying = state(env, &mut log(158, "x"))?;
            assert!(!env.is_same_object(&a, &lying).unwrap());
            let mut held = Vec::new();
            let mut x = 152;
            for (event, at) in [
                (GameEvent::AttackBlock, 3),
                (GameEvent::BlockBreakBefore, 2),
                (GameEvent::BlockBreakAfter, 2),
            ] {
                x += 1;
                let context = EventContext {
                    pos: Some([x, 200, 172]),
                    ..EventContext::default()
                };
                let mut firing = EventFiring::new(event, Default::default(), context);
                let first = hand(env, &mut firing, at)?;
                let next = hand(env, &mut firing, at)?;
                assert!(env.is_same_object(&first, &next).unwrap(), "{event:?}");
                held.push(first);
            }
            // A later delivery while the old object is held cannot prove identity.
            let mut later = EventFiring::new(
                GameEvent::BlockBreakBefore,
                Default::default(),
                EventContext {
                    pos: Some([154, 200, 172]),
                    ..EventContext::default()
                },
            );
            let refused = hand(env, &mut later, 2).unwrap_err();
            assert!(refused.contains("unresolved host identity"), "{refused}");
            // The attack's position is still held when the dig ends.
            let fire = |event, x: i32, dig_stop: Option<HostRef>| {
                let context = EventContext {
                    pos: Some([x, 200, 172]),
                    dig_stop,
                    ..EventContext::default()
                };
                EventFiring::new(event, Default::default(), context)
            };
            let before = GameEvent::BlockBreakBefore;
            let mut attack = fire(GameEvent::AttackBlock, 160, None);
            let attack = hand(env, &mut attack, 3)?;
            // An instant break may pass that very object: still refused.
            let mut instant = fire(before, 160, None);
            let refused = hand(env, &mut instant, 2).unwrap_err();
            assert!(refused.contains("unresolved host identity"), "{refused}");
            let stop = HostRef::dig_stop_pos([160, 200, 172]);
            let mut ended = fire(before, 160, Some(stop.clone()));
            let first = hand(env, &mut ended, 2)?;
            let next = hand(env, &mut ended, 2)?;
            let mut canceled = fire(GameEvent::BlockBreakCanceled, 160, Some(stop));
            let canceled = hand(env, &mut canceled, 2)?;
            let other = HostRef::dig_stop_pos([160, 200, 172]);
            let mut again = fire(before, 160, Some(other));
            let again = hand(env, &mut again, 2)?;
            assert!(env.is_same_object(&first, &next).unwrap());
            assert!(env.is_same_object(&first, &canceled).unwrap());
            assert!(!env.is_same_object(&first, &attack).unwrap());
            assert!(!env.is_same_object(&first, &again).unwrap());
            // With only a finished dig's position held, an unknown one is refused as well.
            let only = HostRef::dig_stop_pos([161, 200, 172]);
            let mut ended = fire(before, 161, Some(only));
            let kept = hand(env, &mut ended, 2)?;
            let mut unknown = fire(before, 161, None);
            let refused = hand(env, &mut unknown, 2).unwrap_err();
            assert!(refused.contains("unresolved host identity"), "{refused}");
            assert!(!kept.is_null());
            Ok(())
        })
        .unwrap();
        attachment.detach().unwrap();
        // SAFETY: session closed and owner detached.
        unsafe { vm.destroy() }.unwrap();
        std::fs::remove_dir_all(out).unwrap();
    }

    #[test]
    #[ignore = "requires pinned Fabric DECAF_MODMETA_SHIMS and DECAF_SCAN_LIBS_CP"]
    fn block_pos_zero_identity() {
        let dir = PathBuf::from(std::env::var_os("DECAF_MODMETA_SHIMS").unwrap());
        let Some((vm, out)) = bridge_fixture_with_shims("block_pos_zero_identity", Some(&dir))
        else {
            return;
        };
        let mut attachment = vm.attach().unwrap();
        // SAFETY: JNI references stay within the attachment.
        let mut env = unsafe { attachment.raw_env() };
        crate::sandbox::register(&mut env).unwrap();
        super::super::scope(&mut env, |env| {
            let facts = Facts::read(dir.join("facts.txt").to_str().unwrap())?;
            let _session = install(State::try_new(StdHost::with_counted_history(), facts)?);
            fn zero<'l>(env: &mut JNIEnv<'l>) -> Result<JObject<'l>, String> {
                env.call_static_method(
                    "net/minecraft/core/BlockPos",
                    "$decaf$get$ZERO",
                    "()Lnet/minecraft/core/BlockPos;",
                    &[],
                )
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))
            }
            // BlockPos.<clinit> stores one new BlockPos(0, 0, 0): every read is that object
            // (toms_storage reads it twice in one initializer).
            let first = zero(env)?;
            let second = zero(env)?;
            assert!(!is_placeholder(env, &first));
            assert!(env.is_same_object(&first, &second).unwrap());
            with(|s| assert_eq!(s.unknown_count(), 0));
            Ok(())
        })
        .unwrap();
        attachment.detach().unwrap();
        // SAFETY: session closed and owner detached.
        unsafe { vm.destroy() }.unwrap();
        std::fs::remove_dir_all(out).unwrap();
    }

    #[test]
    #[ignore = "requires pinned Fabric DECAF_MODMETA_SHIMS and DECAF_SCAN_LIBS_CP"]
    fn block_item_tag_record_identity() {
        let dir = PathBuf::from(std::env::var_os("DECAF_MODMETA_SHIMS").unwrap());
        let Some((vm, out)) =
            bridge_fixture_with_shims("block_item_tag_record_identity", Some(&dir))
        else {
            return;
        };
        let mut attachment = vm.attach().unwrap();
        // SAFETY: JNI references stay within the attachment.
        let mut env = unsafe { attachment.raw_env() };
        crate::sandbox::register(&mut env).unwrap();
        super::super::scope(&mut env, |env| {
            let facts = Facts::read(dir.join("facts.txt").to_str().unwrap())?;
            let _session = install(State::try_new(StdHost::with_counted_history(), facts)?);

            const KEY: &str = "Lnet/minecraft/tags/TagKey;";
            fn get<'l>(env: &mut JNIEnv<'l>, name: &str) -> Result<JObject<'l>, String> {
                env.call_static_method(
                    "net/minecraft/tags/BlockItemTags",
                    format!("$decaf$get${name}"),
                    "()Lnet/minecraft/tags/BlockItemTagId;",
                    &[],
                )
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))
            }
            fn part<'l>(
                env: &mut JNIEnv<'l>,
                record: &JObject,
                accessor: &str,
            ) -> Result<JObject<'l>, String> {
                env.call_method(record, accessor, format!("(){KEY}"), &[])
                    .and_then(|v| v.l())
                    .map_err(|_| crate::java_error(env))
            }
            let rows: Vec<Vec<&str>> =
                include_str!("../../../horizon-native-java/src/block_item_tags_26_3.tsv")
                    .lines()
                    .map(|row| row.split('\t').collect())
                    .collect();
            let mut roots: Vec<JObject> = Vec::new();
            for row in &rows {
                let first = get(env, row[0])?;
                let second = get(env, row[0])?;
                assert!(!is_placeholder(env, &first), "{}", row[0]);
                // One record per field for the whole run, as in Java.
                assert!(env.is_same_object(&first, &second).unwrap());
                assert!(
                    roots
                        .iter()
                        .all(|other| !env.is_same_object(&first, other).unwrap())
                );
                let block = part(env, &first, "block")?;
                let item = part(env, &first, "item")?;
                assert!(!is_placeholder(env, &block) && !is_placeholder(env, &item));
                // Same id, different registries: two different interned keys.
                assert!(!env.is_same_object(&block, &item).unwrap());
                // The accessor reads the stored component: the same key every time.
                let again = part(env, &second, "block")?;
                assert!(env.is_same_object(&block, &again).unwrap());
                for local in [block, item, again, second] {
                    env.delete_local_ref(local).unwrap();
                }
                roots.push(first);
            }
            assert_eq!(roots.len(), 83);
            // BlockItemTags.DIRT is BlockItemTagId.create("dirt"): its block key is the
            // interned key BlockTags.DIRT also holds.
            let dirt = get(env, "DIRT")?;
            let block = part(env, &dirt, "block")?;
            let interned = env
                .call_static_method(
                    "net/minecraft/tags/BlockTags",
                    "$decaf$get$DIRT",
                    format!("(){KEY}"),
                    &[],
                )
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            assert!(env.is_same_object(&block, &interned).unwrap());
            // SIGNS pairs two different ids.
            let signs = get(env, "SIGNS")?;
            let (sb, si) = (part(env, &signs, "block")?, part(env, &signs, "item")?);
            assert!(!env.is_same_object(&sb, &si).unwrap());
            with(|s| assert_eq!(s.unknown_count(), 0));
            Ok(())
        })
        .unwrap();
        attachment.detach().unwrap();
        // SAFETY: session closed and owner detached.
        unsafe { vm.destroy() }.unwrap();
        std::fs::remove_dir_all(out).unwrap();
    }

    #[test]
    #[ignore = "requires pinned Fabric DECAF_MODMETA_SHIMS and DECAF_SCAN_LIBS_CP"]
    fn wood_record_initializer_identity() {
        let dir = PathBuf::from(std::env::var_os("DECAF_MODMETA_SHIMS").unwrap());
        let Some((vm, out)) =
            bridge_fixture_with_shims("wood_record_initializer_identity", Some(&dir))
        else {
            return;
        };
        let mut attachment = vm.attach().unwrap();
        // SAFETY: JNI references stay within the attachment.
        let mut env = unsafe { attachment.raw_env() };
        crate::sandbox::register(&mut env).unwrap();
        super::super::scope(&mut env, |env| {
            let facts = Facts::read(dir.join("facts.txt").to_str().unwrap())?;
            let _session = install(State::try_new(StdHost::with_counted_history(), facts)?);

            let set = "net/minecraft/world/level/block/state/properties/BlockSetType";
            let wood = "net/minecraft/world/level/block/state/properties/WoodType";
            let sound = "net/minecraft/world/level/block/SoundType";
            let event = "net/minecraft/sounds/SoundEvent";
            let mut roots = Vec::new();
            for row in include_str!("wood_26_3.tsv").lines() {
                let row: Vec<_> = row.split('\t').collect();
                let owner = if row[0] == "BlockSetType" { set } else { wood };
                let mut get = || {
                    env.call_static_method(
                        owner,
                        format!("$decaf$get${}", row[1]),
                        format!("()L{owner};"),
                        &[],
                    )
                    .and_then(|v| v.l())
                    .map_err(|_| crate::java_error(env))
                };
                let first = get()?;
                let second = get()?;
                assert!(!is_placeholder(env, &first));
                assert!(env.is_same_object(&first, &second).unwrap());
                assert!(
                    roots
                        .iter()
                        .all(|other: &JObject| !env.is_same_object(&first, other).unwrap())
                );
                let name = env
                    .call_method(&first, "name", "()Ljava/lang/String;", &[])
                    .and_then(|v| v.l())
                    .map_err(|_| crate::java_error(env))?;
                let actual: String = env
                    .get_string(&jni::objects::JString::from(name))
                    .unwrap()
                    .into();
                assert_eq!(actual, row[2]);
                // What a door constructor's first argument is known by.
                let constant = super::super::retrying(env, |s, env| {
                    let record = s.decode_value(env, &first, "Ljava/lang/Object;")?;
                    Ok(s.block_set_type(&record))
                })
                .map_err(|failure| format!("decoding block set type failed: {failure:?}"))?;
                assert_eq!(constant, (owner == set).then_some(row[1]));
                let edges = if owner == wood {
                    vec![
                        ("setType", set, set, row[3]),
                        ("soundType", sound, sound, row[4]),
                        ("hangingSignSoundType", sound, sound, row[5]),
                        (
                            "fenceGateOpen",
                            event,
                            "net/minecraft/sounds/SoundEvents",
                            row[7],
                        ),
                    ]
                } else {
                    let hand = env
                        .call_method(&first, "canOpenByHand", "()Z", &[])
                        .and_then(|v| v.z())
                        .map_err(|_| crate::java_error(env))?;
                    assert_eq!(hand, row[3] == "true");
                    vec![
                        ("soundType", sound, sound, row[7]),
                        (
                            "doorOpen",
                            event,
                            "net/minecraft/sounds/SoundEvents",
                            row[9],
                        ),
                    ]
                };
                for (getter, ty, class, field) in edges {
                    let expected = env
                        .call_static_method(
                            class,
                            format!("$decaf$get${field}"),
                            format!("()L{ty};"),
                            &[],
                        )
                        .and_then(|v| v.l())
                        .map_err(|_| crate::java_error(env))?;
                    let actual = env
                        .call_method(&first, getter, format!("()L{ty};"), &[])
                        .and_then(|v| v.l())
                        .map_err(|_| crate::java_error(env))?;
                    assert!(!is_placeholder(env, &actual));
                    assert!(env.is_same_object(&actual, &expected).unwrap());
                    env.delete_local_ref(actual).unwrap();
                    env.delete_local_ref(expected).unwrap();
                }
                roots.push(first);
            }
            assert_eq!(roots.len(), 31);
            with(|s| assert_eq!(s.unknown_count(), 0));
            Ok(())
        })
        .unwrap();
        attachment.detach().unwrap();
        // SAFETY: session closed and owner detached.
        unsafe { vm.destroy() }.unwrap();
        std::fs::remove_dir_all(out).unwrap();
    }

    #[test]
    #[ignore = "requires pinned Fabric DECAF_MODMETA_SHIMS and DECAF_SCAN_LIBS_CP"]
    fn equipment_sound_and_asset_identity() {
        let dir = PathBuf::from(std::env::var_os("DECAF_MODMETA_SHIMS").unwrap());
        let Some((vm, out)) =
            bridge_fixture_with_shims("equipment_sound_and_asset_identity", Some(&dir))
        else {
            return;
        };
        let mut attachment = vm.attach().unwrap();
        // SAFETY: JNI references stay within the attachment.
        let mut env = unsafe { attachment.raw_env() };
        crate::sandbox::register(&mut env).unwrap();
        super::super::scope(&mut env, |env| {
            let facts = Facts::read(dir.join("facts.txt").to_str().unwrap())?;
            let _session = install(State::try_new(StdHost::with_counted_history(), facts)?);
            let registry = env
                .call_static_method(
                    "net/minecraft/core/registries/BuiltInRegistries",
                    "$decaf$get$SOUND_EVENT",
                    "()Lnet/minecraft/core/Registry;",
                    &[],
                )
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            let event = env
                .call_static_method(
                    "net/minecraft/sounds/SoundEvents",
                    "$decaf$get$SHEARS_SNIP",
                    "()Lnet/minecraft/sounds/SoundEvent;",
                    &[],
                )
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            let mut wrap = || {
                env.call_method(
                    &registry,
                    "wrapAsHolder",
                    "(Ljava/lang/Object;)Lnet/minecraft/core/Holder;",
                    &[JValue::Object(&event)],
                )
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))
            };
            let first = wrap()?;
            let second = wrap()?;
            assert!(env.is_same_object(&first, &second).unwrap());
            assert!(!is_placeholder(env, &first));
            let mut prior = vec![first];
            for (owner, name, ty) in [
                (
                    "net/minecraft/world/item/equipment/EquipmentAssets",
                    "ROOT_ID",
                    "net/minecraft/resources/ResourceKey",
                ),
                (
                    "net/minecraft/sounds/SoundEvents",
                    "ARMOR_EQUIP_GENERIC",
                    "net/minecraft/core/Holder",
                ),
                (
                    "net/minecraft/sounds/SoundEvents",
                    "AMBIENT_CAVE",
                    "net/minecraft/core/Holder$Reference",
                ),
                (
                    "net/minecraft/sounds/SoundEvents",
                    "ARMOR_EQUIP_NETHERITE",
                    "net/minecraft/core/Holder",
                ),
                (
                    "net/minecraft/sounds/SoundEvents",
                    "ARMOR_EQUIP_IRON",
                    "net/minecraft/core/Holder",
                ),
                (
                    "net/minecraft/sounds/SoundEvents",
                    "ARMOR_EQUIP_LEATHER",
                    "net/minecraft/core/Holder",
                ),
            ] {
                let mut get = || {
                    env.call_static_method(
                        owner,
                        format!("$decaf$get${name}"),
                        format!("()L{ty};"),
                        &[],
                    )
                    .and_then(|v| v.l())
                    .map_err(|_| crate::java_error(env))
                };
                let obj = get()?;
                let other = get()?;
                assert!(!is_placeholder(env, &obj));
                assert!(env.is_same_object(&obj, &other).unwrap());
                assert!(
                    prior
                        .iter()
                        .all(|last: &JObject| !env.is_same_object(&obj, last).unwrap())
                );
                if ty.contains("/Holder") {
                    let key = env
                        .call_method(&obj, "key", "()Lnet/minecraft/resources/ResourceKey;", &[])
                        .and_then(|v| v.l())
                        .map_err(|_| crate::java_error(env))?;
                    assert!(!is_placeholder(env, &key));
                    let lookup = env
                        .call_method(
                            &registry,
                            "get",
                            "(Lnet/minecraft/resources/ResourceKey;)Ljava/util/Optional;",
                            &[JValue::Object(&key)],
                        )
                        .and_then(|v| v.l())
                        .map_err(|_| crate::java_error(env))?;
                    let held = env
                        .call_method(&lookup, "get", "()Ljava/lang/Object;", &[])
                        .and_then(|v| v.l())
                        .map_err(|_| crate::java_error(env))?;
                    assert!(env.is_same_object(&obj, &held).unwrap());
                    assert!(env.call_method(&obj, "isBound", "()Z", &[]).is_err());
                    env.exception_clear().unwrap();
                }
                prior.push(obj);
            }
            with(|s| assert_eq!(s.unknown_count(), 5));
            Ok(())
        })
        .unwrap();
        attachment.detach().unwrap();
        // SAFETY: the session has closed and the owner detached.
        unsafe { vm.destroy() }.unwrap();
        std::fs::remove_dir_all(out).unwrap();
    }

    #[test]
    #[ignore = "requires pinned Fabric DECAF_MODMETA_SHIMS and DECAF_SCAN_LIBS_CP"]
    fn block_variant_and_equipment_slot_identity() {
        let dir = PathBuf::from(std::env::var_os("DECAF_MODMETA_SHIMS").unwrap());
        let Some((vm, out)) =
            bridge_fixture_with_shims("block_variant_and_equipment_slot_identity", Some(&dir))
        else {
            return;
        };
        let mut attachment = vm.attach().unwrap();
        // SAFETY: JNI references stay within the attachment.
        let mut env = unsafe { attachment.raw_env() };
        crate::sandbox::register(&mut env).unwrap();
        super::super::scope(&mut env, |env| {
            let facts = Facts::read(dir.join("facts.txt").to_str().unwrap())?;
            let _session = install(State::try_new(StdHost::with_counted_history(), facts)?);
            let armor = "net/minecraft/world/item/equipment/ArmorType";
            for (field, text) in [
                ("HELMET", "helmet"),
                ("CHESTPLATE", "chestplate"),
                ("LEGGINGS", "leggings"),
                ("BOOTS", "boots"),
                ("BODY", "body"),
            ] {
                let raw = env
                    .get_static_field(armor, field, format!("L{armor};"))
                    .unwrap()
                    .l()
                    .unwrap();
                let expected = super::super::intern_string(env, text).unwrap();
                let actual = env
                    .call_method(&raw, "getName", "()Ljava/lang/String;", &[])
                    .and_then(|v| v.l())
                    .map_err(|_| crate::java_error(env));
                assert!(actual.is_ok(), "ArmorType.getName for {field}: {actual:?}");
                let actual = actual?;
                assert!(env.is_same_object(&actual, &expected).unwrap(), "{field}");
            }
            let variant = "net/minecraft/data/BlockFamily$Variant";
            for (field, text) in [
                ("SIGN", "sign"),
                ("WALL_SIGN", "wall_sign"),
                ("HANGING_SIGN", "hanging_sign"),
                ("WALL_HANGING_SIGN", "wall_hanging_sign"),
                ("CUSTOM_FENCE", "fence"),
                ("FENCE", "fence"),
                ("CUSTOM_FENCE_GATE", "fence_gate"),
                ("STRIPPED_LOG", "stripped_log"),
            ] {
                let raw = env
                    .get_static_field(variant, field, format!("L{variant};"))
                    .unwrap()
                    .l()
                    .unwrap();
                let expected = super::super::intern_string(env, text).unwrap();
                for _ in 0..2 {
                    let actual = env
                        .call_method(&raw, "getRecipeGroup", "()Ljava/lang/String;", &[])
                        .and_then(|v| v.l())
                        .map_err(|_| crate::java_error(env))?;
                    assert!(env.is_same_object(&actual, &expected).unwrap(), "{field}");
                }
            }
            let slot = "net/minecraft/world/entity/EquipmentSlot";
            let group = "net/minecraft/world/entity/EquipmentSlotGroup";
            for field in [
                "HEAD", "CHEST", "LEGS", "FEET", "BODY", "MAINHAND", "OFFHAND", "SADDLE",
            ] {
                let raw = env
                    .get_static_field(slot, field, format!("L{slot};"))
                    .unwrap()
                    .l()
                    .unwrap();
                let expected = env
                    .get_static_field(group, field, format!("L{group};"))
                    .unwrap()
                    .l()
                    .unwrap();
                let actual = env
                    .call_static_method(
                        group,
                        "bySlot",
                        format!("(L{slot};)L{group};"),
                        &[JValue::Object(&raw)],
                    )
                    .and_then(|v| v.l())
                    .map_err(|_| crate::java_error(env))?;
                assert!(env.is_same_object(&actual, &expected).unwrap(), "{field}");
            }
            assert_eq!(
                with(|state| state.backend.host().unknown_host_call_count()),
                0
            );
            Ok(())
        })
        .unwrap();
        attachment.detach().unwrap();
        // SAFETY: the session has closed and the owner detached.
        unsafe { vm.destroy() }.unwrap();
        std::fs::remove_dir_all(out).unwrap();
    }

    #[test]
    fn only_captured_map_color_keys_are_canonical_and_pinned() {
        let mut state = State::new(StdHost::with_counted_history(), Facts::default());
        // w1220-p1: all 62 captured 26.3 names are canonical; other spellings are not.
        for key in [
            "ICE",
            "WATER",
            "ice",
            "WOOD",
            "COLOR_GRAY",
            "STONE",
            "PLANT",
            "TERRACOTTA_RED",
            "RAW_IRON",
            "NONE",
            "UNKNOWN",
            "",
        ] {
            let color = HostRef::new(HostKind::MapColor, key);
            let captured = !matches!(key, "ice" | "UNKNOWN" | "");
            assert_eq!(color.canonical(), captured);
            assert_eq!(state.should_session_pin(&Value::Host(color)), captured);
        }
    }

    /// Exercise generated static getters and the real setter descriptors in
    /// two bridge sessions. A field without captured identity stays opaque.
    #[test]
    #[ignore = "requires pinned Fabric DECAF_MODMETA_SHIMS and DECAF_SCAN_LIBS_CP"]
    fn block_builder_opaque_stores_and_captured_color_pins() {
        let dir = PathBuf::from(std::env::var_os("DECAF_MODMETA_SHIMS").unwrap());
        let Some((vm, out)) = bridge_fixture_with_shims(
            "block_builder_opaque_stores_and_captured_color_pins",
            Some(&dir),
        ) else {
            return;
        };
        let mut attachment = vm.attach().unwrap();
        // SAFETY: all JNI references stay within this attachment.
        let mut env = unsafe { attachment.raw_env() };
        crate::sandbox::register(&mut env).unwrap();
        let mut previous = Vec::new();
        for _ in 0..2 {
            super::super::scope(&mut env, |env| {
                let facts = Facts::read(dir.join("facts.txt").to_str().unwrap())?;
                let _session = install(State::try_new(StdHost::with_counted_history(), facts)?);
                let color = "net/minecraft/world/level/material/MapColor";
                let sound = "net/minecraft/world/level/block/SoundType";
                let props = "net/minecraft/world/level/block/state/BlockBehaviour$Properties";
                let mut held = Vec::new();
                for (color, field, kind) in [
                    (color, "ICE", HostKind::MapColor),
                    (color, "WATER", HostKind::MapColor),
                    (color, "WOOD", HostKind::MapColor),
                    (color, "COLOR_GRAY", HostKind::MapColor),
                    (sound, "WOOD", HostKind::SoundType),
                    (sound, "STONE", HostKind::SoundType),
                ] {
                    let mut get = || {
                        env.call_static_method(
                            color,
                            format!("$decaf$get${field}"),
                            format!("()L{color};"),
                            &[],
                        )
                        .and_then(|v| v.l())
                        .map_err(|_| crate::java_error(env))
                    };
                    let first = get()?;
                    let second = get()?;
                    assert!(env.is_same_object(&first, &second).unwrap());
                    for other in previous.iter().chain(&held) {
                        assert!(!env.is_same_object(&first, other).unwrap());
                    }
                    with(|s| {
                        let value = s
                            .decode_value(env, &first, &format!("L{color};"))
                            .ok()
                            .unwrap();
                        assert_eq!(value, Value::Host(HostRef::new(kind, field)));
                        assert!(s.session_pins.contains_key(&s.handles.id(&value).unwrap()));
                    });
                    held.push(env.new_global_ref(&first).unwrap());
                }
                previous = held;
                with(|s| {
                    // Not a 26.3 constant (w1220-p1 capture): no identity to forge.
                    let forged = Value::Host(HostRef::new(HostKind::MapColor, "NOT_A_COLOR"));
                    assert!(matches!(
                        s.encode_value(env, forged, &format!("L{color};")),
                        Err(Fail::Refuse(_))
                    ));
                });
                let builder = env
                    .call_static_method(props, "of", format!("()L{props};"), &[])
                    .and_then(|v| v.l())
                    .map_err(|_| crate::java_error(env))?;
                assert_eq!(with(|s| s.backend.host().unknown_host_call_count()), 0);
                // w1220-p1: every captured MapColor and SoundType constant now keeps its own
                // identity, so these reads are values rather than counted placeholders. The
                // setter still returns the builder itself.
                for (owner, method) in [(color, "mapColor"), (sound, "sound")] {
                    let value = env
                        .call_static_method(owner, "$decaf$get$GRASS", format!("()L{owner};"), &[])
                        .and_then(|v| v.l())
                        .map_err(|_| crate::java_error(env))?;
                    assert!(
                        !env.call_static_method(
                            "decaf/rt/Placeholders",
                            "isPlaceholder",
                            "(Ljava/lang/Object;)Z",
                            &[JValue::Object(&value)]
                        )
                        .and_then(|v| v.z())
                        .map_err(|_| crate::java_error(env))?
                    );
                    // `previous` now holds this session's six captured constants.
                    for other in &previous {
                        assert!(!env.is_same_object(&value, other).unwrap());
                    }
                    let answer = env
                        .call_method(
                            &builder,
                            method,
                            format!("(L{owner};)L{props};"),
                            &[JValue::Object(&value)],
                        )
                        .and_then(|v| v.l())
                        .map_err(|_| crate::java_error(env))?;
                    assert!(env.is_same_object(&builder, &answer).unwrap());
                }
                assert_eq!(with(|s| s.backend.host().unknown_host_call_count()), 0);
                // Enum constants are real JVM objects. PushReaction is now a modelled game
                // enum (captured declaration order), so the conversion to a host argument no
                // longer counts, and the setter still returns the builder.
                let reaction = "net/minecraft/world/level/material/PushReaction";
                let popped = env
                    .get_static_field(reaction, "POPPED", format!("L{reaction};"))
                    .and_then(|v| v.l())
                    .map_err(|_| crate::java_error(env))?;
                for _ in 0..2 {
                    let answer = env
                        .call_method(
                            &builder,
                            "pushReaction",
                            format!("(L{reaction};)L{props};"),
                            &[JValue::Object(&popped)],
                        )
                        .and_then(|v| v.l())
                        .map_err(|_| crate::java_error(env))?;
                    assert!(env.is_same_object(&builder, &answer).unwrap());
                    assert_eq!(with(|s| s.backend.host().unknown_host_call_count()), 0);
                }
                // Identity alone cannot implement the delayed
                // dye.getMapColor() function on an unregistered builder.
                let dye = "net/minecraft/world/item/DyeColor";
                let red = env
                    .get_static_field(dye, "RED", format!("L{dye};"))
                    .and_then(|v| v.l())
                    .map_err(|_| crate::java_error(env))?;
                let result = env.call_method(
                    &builder,
                    "mapColor",
                    format!("(L{dye};)L{props};"),
                    &[JValue::Object(&red)],
                );
                assert!(result.is_err(), "live dye reached a generic setter");
                let error = crate::java_error(env);
                assert!(
                    error.contains("#mapColor(Lnet/minecraft/world/item/DyeColor;"),
                    "{error}"
                );
                assert_eq!(with(|s| s.backend.host().unknown_host_call_count()), 1);
                Ok(())
            })
            .unwrap();
        }
        drop(previous);
        attachment.detach().unwrap();
        // SAFETY: both sessions have closed and the owner detached.
        unsafe { vm.destroy() }.unwrap();
        std::fs::remove_dir_all(out).unwrap();
    }

    #[test]
    fn block_state_property_needs_the_verified_fabric_table() {
        let mut facts = Facts::default();
        facts.insert_class(super::super::ENUM_PROPERTY, Shim::default());
        facts.insert_class(super::super::BOOLEAN_PROPERTY, Shim::default());
        facts.insert_class(super::super::INTEGER_PROPERTY, Shim::default());
        facts.set_full_surface_digest(
            "c7d02f8d9c00c8cf17c54e7efd5bc67dc18f331bb140c76a0ae6fe20b8ec44cd",
        );
        let mut state = State::new(StdHost::with_counted_history(), facts);
        for key in [
            "HORIZONTAL_FACING",
            "DOOR_HINGE",
            "WATERLOGGED",
            "HALF",
            "OPEN",
            "HAS_BOTTLE_0",
            "HATCH",
            "EGGS",
            "AGE_3",
            "DUSTED",
            "ROTATION_16",
            "LEVEL_HONEY",
            "LayeredCauldronBlock.LEVEL",
        ] {
            let handle = HostRef::new(HostKind::BlockStateProperty, key);
            assert!(state.exact_shim_class(&handle).is_none());
            assert!(!state.should_session_pin(&Value::Host(handle)));
        }
    }

    /// Without the verified table nothing is allocated as a `BrushableBlock`, and a jar's own one,
    /// whose handle names that class too, never is, nor is it pinned for the session.
    #[test]
    fn brushable_block_needs_the_verified_fabric_table() {
        const BRUSHABLE: &str = "net/minecraft/world/level/block/BrushableBlock";
        let mut facts = Facts::default();
        facts.insert_class(BRUSHABLE, Shim::default());
        facts.set_full_surface_digest(
            "c7d02f8d9c00c8cf17c54e7efd5bc67dc18f331bb140c76a0ae6fe20b8ec44cd",
        );
        let mut state = State::new(StdHost::with_counted_history(), facts);
        for id in ["suspicious_sand", "suspicious_gravel"] {
            let handle = HostRef::new(
                HostKind::GameRegistryObject,
                format!("game/block/minecraft:{id}"),
            );
            assert_eq!(
                state.backend.host().brushable_block_class(&handle),
                Some(BRUSHABLE)
            );
            assert!(state.exact_shim_class(&handle).is_none());
        }
        let own = HostRef::new(HostKind::JarObject, format!("{BRUSHABLE}#1"));
        assert_eq!(own.class(), Some(BRUSHABLE));
        assert!(state.exact_shim_class(&own).is_none());
        assert!(!state.should_session_pin(&Value::Host(own)));
    }

    /// The constants need the verified table too, and a mod's own material, whose handle names
    /// the same class, is never bare-allocated nor pinned for the session.
    #[test]
    fn tool_material_needs_the_verified_fabric_table() {
        let class = super::super::TOOL_MATERIAL;
        let mut facts = Facts::default();
        facts.insert_class(class, Shim::default());
        facts.set_full_surface_digest(
            "c7d02f8d9c00c8cf17c54e7efd5bc67dc18f331bb140c76a0ae6fe20b8ec44cd",
        );
        let mut state = State::new(StdHost::with_counted_history(), facts);
        let iron = state
            .backend
            .static_field(&MethodRef {
                owner: class.into(),
                name: "IRON".into(),
                descriptor: format!("L{class};"),
            })
            .unwrap();
        let Value::Host(handle) = &iron else {
            panic!("a handle: {iron:?}");
        };
        assert!(state.backend.host().is_tool_material_constant(handle));
        assert!(state.exact_shim_class(handle).is_none());
        assert!(!state.should_session_pin(&iron));
        for key in [format!("{class}#01"), format!("{class}#900000")] {
            let own = HostRef::new(HostKind::JarObject, key);
            assert_eq!(own.class(), Some(class));
            assert!(!state.backend.host().is_tool_material_constant(&own));
            assert!(state.exact_shim_class(&own).is_none());
            assert!(!state.should_session_pin(&Value::Host(own)));
        }
        assert_eq!(state.unknown_count(), 0);
    }

    /// A vanilla type needs the verified table too, and no other handle of the class is
    /// bare-allocated or pinned for the session.
    #[test]
    fn a_vanilla_poi_type_needs_the_verified_fabric_table() {
        let class = super::super::poi_types::OWNER;
        let mut facts = Facts::default();
        facts.insert_class(class, Shim::default());
        let mut state = State::new(StdHost::with_counted_history(), facts);
        let own = format!("{class}#01");
        for (kind, key, vanilla) in [
            (HostKind::VanillaPoiType, "minecraft:armorer", true),
            (HostKind::VanillaPoiType, "demo:desk", false),
            (HostKind::JarObject, own.as_str(), false),
        ] {
            let handle = HostRef::new(kind, key);
            assert_eq!(handle.class(), Some(class));
            assert_eq!(handle.is_vanilla_poi_type(), vanilla);
            assert!(state.exact_shim_class(&handle).is_none());
            assert!(!state.should_session_pin(&Value::Host(handle)));
        }
        assert_eq!(state.unknown_count(), 0);
    }

    /// Farmer's Delight: `SkilletItem.<clinit>` stores `ToolMaterial.IRON`, then its item and the
    /// knives read every accessor. Each constant is one real `ToolMaterial` for the session, its
    /// tags are the objects the tag fields hold, and what the host cannot know stays counted.
    #[test]
    #[ignore = "requires pinned Fabric DECAF_MODMETA_SHIMS and DECAF_SCAN_LIBS_CP"]
    fn vanilla_tool_materials_cross_with_their_values() {
        let dir = PathBuf::from(std::env::var_os("DECAF_MODMETA_SHIMS").unwrap());
        let Some((vm, out)) =
            bridge_fixture_with_shims("vanilla_tool_materials_cross_with_their_values", Some(&dir))
        else {
            return;
        };
        let mut attachment = vm.attach().unwrap();
        // SAFETY: JNI references stay within the attachment.
        let mut env = unsafe { attachment.raw_env() };
        crate::sandbox::register(&mut env).unwrap();
        super::super::scope(&mut env, |env| {
            let facts = Facts::read(dir.join("facts.txt").to_str().unwrap())?;
            let _session = install(State::try_new(StdHost::with_counted_history(), facts)?);
            let class = super::super::TOOL_MATERIAL;
            let tag = "net/minecraft/tags/TagKey";
            fn read<'l>(
                env: &mut JNIEnv<'l>,
                owner: &str,
                field: &str,
                ty: &str,
            ) -> Result<JObject<'l>, String> {
                env.call_static_method(
                    owner,
                    format!("$decaf$get${field}"),
                    format!("()L{ty};"),
                    &[],
                )
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))
            }
            fn equals(env: &mut JNIEnv, a: &JObject, b: &JObject) -> Result<bool, String> {
                env.call_method(a, "equals", "(Ljava/lang/Object;)Z", &[JValue::Object(b)])
                    .and_then(|v| v.z())
                    .map_err(|_| crate::java_error(env))
            }
            let mut constants = Vec::new();
            for (field, durability, speed, bonus, enchant, incorrect, repair) in [
                ("WOOD", 59, 2.0, 0.0, 15, "WOODEN", "WOODEN"),
                ("STONE", 131, 4.0, 1.0, 5, "STONE", "STONE"),
                ("COPPER", 190, 5.0, 1.0, 13, "COPPER", "COPPER"),
                ("IRON", 250, 6.0, 2.0, 14, "IRON", "IRON"),
                ("DIAMOND", 1561, 8.0, 3.0, 10, "DIAMOND", "DIAMOND"),
                ("GOLD", 32, 12.0, 0.0, 22, "GOLD", "GOLD"),
                ("NETHERITE", 2031, 9.0, 4.0, 15, "NETHERITE", "NETHERITE"),
            ] {
                let first = read(env, class, field, class)?;
                let again = read(env, class, field, class)?;
                assert!(!first.is_null() && !is_placeholder(env, &first), "{field}");
                assert!(env.is_same_object(&first, &again).unwrap(), "{field}");
                let exact = env.find_class(class).unwrap();
                let made = env.get_object_class(&first).unwrap();
                assert!(env.is_same_object(&made, &exact).unwrap(), "{field}");
                let int = |env: &mut JNIEnv, name: &str| {
                    env.call_method(&first, name, "()I", &[])
                        .unwrap()
                        .i()
                        .unwrap()
                };
                assert_eq!(int(env, "durability"), durability, "{field}");
                assert_eq!(int(env, "enchantmentValue"), enchant, "{field}");
                let float = |env: &mut JNIEnv, name: &str| {
                    env.call_method(&first, name, "()F", &[])
                        .unwrap()
                        .f()
                        .unwrap()
                };
                assert_eq!(float(env, "speed"), speed, "{field}");
                assert_eq!(float(env, "attackDamageBonus"), bonus, "{field}");
                for (accessor, owner, name) in [
                    (
                        "incorrectBlocksForDrops",
                        "net/minecraft/tags/BlockTags",
                        format!("INCORRECT_FOR_{incorrect}_TOOL"),
                    ),
                    (
                        "repairItems",
                        "net/minecraft/tags/ItemTags",
                        format!("{repair}_TOOL_MATERIALS"),
                    ),
                ] {
                    let held = env
                        .call_method(&first, accessor, format!("()L{tag};"), &[])
                        .and_then(|v| v.l())
                        .map_err(|_| crate::java_error(env))?;
                    let static_tag = read(env, owner, &name, tag)?;
                    assert!(!is_placeholder(env, &held), "{field}.{accessor}");
                    assert!(
                        env.is_same_object(&held, &static_tag).unwrap(),
                        "{field}.{accessor}"
                    );
                }
                for other in &constants {
                    assert!(!env.is_same_object(&first, other).unwrap(), "{field}");
                    assert!(!equals(env, &first, other)?, "{field}");
                }
                assert!(equals(env, &first, &again)?, "{field}");
                assert!(!equals(env, &first, &JObject::null())?, "{field}");
                constants.push(first);
            }
            with(|s| assert_eq!(s.unknown_count(), 0));

            // A mod's own material is its own object, with its own numbers.
            let own = env
                .new_object(
                    class,
                    format!("(L{tag};IFFIL{tag};)V"),
                    &[
                        JValue::Object(&JObject::null()),
                        JValue::Int(250),
                        JValue::Float(6.0),
                        JValue::Float(2.0),
                        JValue::Int(14),
                        JValue::Object(&JObject::null()),
                    ],
                )
                .map_err(|_| crate::java_error(env))?;
            assert!(
                !constants
                    .iter()
                    .any(|c| env.is_same_object(&own, c).unwrap())
            );
            assert_eq!(
                env.call_method(&own, "durability", "()I", &[])
                    .unwrap()
                    .i()
                    .unwrap(),
                250
            );
            with(|s| assert_eq!(s.unknown_count(), 0));

            // Unknown to the host: counted, and never a value the mod could use.
            for (index, constant) in constants.iter().enumerate() {
                assert!(equals(env, constant, &own).is_err());
                assert!(env.call_method(constant, "hashCode", "()I", &[]).is_err());
                let _ = crate::java_error(env);
                assert!(
                    env.call_method(constant, "toString", "()Ljava/lang/String;", &[])
                        .is_err()
                );
                let _ = crate::java_error(env);
                with(|s| assert_eq!(s.unknown_count(), 3 * (index + 1)));
            }
            Ok(())
        })
        .unwrap();
        attachment.detach().unwrap();
        // SAFETY: session closed and owner detached.
        unsafe { vm.destroy() }.unwrap();
        std::fs::remove_dir_all(out).unwrap();
    }

    /// Generated getters retain one identity per admitted captured property
    /// within each session. A legacy marker remains ordinary Java text.
    #[test]
    #[ignore = "requires pinned Fabric DECAF_MODMETA_SHIMS and DECAF_SCAN_LIBS_CP"]
    fn block_state_property_static_identity() {
        let dir = PathBuf::from(std::env::var_os("DECAF_MODMETA_SHIMS").unwrap());
        let Some((vm, out)) =
            bridge_fixture_with_shims("block_state_property_static_identity", Some(&dir))
        else {
            return;
        };
        let mut attachment = vm.attach().unwrap();
        // SAFETY: all JNI references stay within this attachment.
        let mut env = unsafe { attachment.raw_env() };
        crate::sandbox::register(&mut env).unwrap();
        let mut previous = Vec::new();
        for _ in 0..2 {
            super::super::scope(&mut env, |env| {
                let facts = Facts::read(dir.join("facts.txt").to_str().unwrap())?;
                let _session = install(State::try_new(StdHost::with_counted_history(), facts)?);
                let package = "net/minecraft/world/level/block/state/properties";
                let owner = format!("{package}/BlockStateProperties");
                with(|s| {
                    for class in [
                        super::super::ENUM_PROPERTY, super::super::BOOLEAN_PROPERTY,
                        super::super::INTEGER_PROPERTY, super::super::COLOR_COLLECTION,
                    ] {
                        let other = HostRef::new(HostKind::JarObject, format!("{class}#1"));
                        assert_eq!(other.class(), Some(class));
                        assert!(s.exact_shim_class(&other).is_none());
                        assert!(!s.should_session_pin(&Value::Host(other)));
                    }
                    for key in [
                        "AGE_7", "HAS_BOTTLE_3", "half", "LEVEL_CAULDRON", "dusted",
                        "DRIED_GHAST_HYDRATION_LEVELS", "BrushableBlock.DUSTED",
                    ] {
                        let other = HostRef::new(HostKind::BlockStateProperty, key);
                        assert!(s.exact_shim_class(&other).is_none());
                        assert!(!s.should_session_pin(&Value::Host(other)));
                    }
                });
                let mut held = Vec::new();
                for (field, class, text) in [
                    ("AGE_3", "IntegerProperty", "IntegerProperty{name=age, clazz=class java.lang.Integer, values=[0, 1, 2, 3]}"),
                    // The same domain as AGE_3: `held` below proves a separate JVM object.
                    ("DUSTED", "IntegerProperty", "IntegerProperty{name=dusted, clazz=class java.lang.Integer, values=[0, 1, 2, 3]}"),
                    ("ROTATION_16", "IntegerProperty", "IntegerProperty{name=rotation, clazz=class java.lang.Integer, values=[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15]}"),
                    ("LEVEL_HONEY", "IntegerProperty", "IntegerProperty{name=honey_level, clazz=class java.lang.Integer, values=[0, 1, 2, 3, 4, 5]}"),
                    ("HATCH", "IntegerProperty", "IntegerProperty{name=hatch, clazz=class java.lang.Integer, values=[0, 1, 2]}"),
                    ("EGGS", "IntegerProperty", "IntegerProperty{name=eggs, clazz=class java.lang.Integer, values=[1, 2, 3, 4]}"),
                    ("HORIZONTAL_FACING", "EnumProperty", "EnumProperty{name=facing, clazz=class net.minecraft.core.Direction, values=[north, south, west, east]}"),
                    ("DOOR_HINGE", "EnumProperty", "EnumProperty{name=hinge, clazz=class net.minecraft.world.level.block.state.properties.DoorHingeSide, values=[left, right]}"),
                    ("WATERLOGGED", "BooleanProperty", "BooleanProperty{name=waterlogged, clazz=class java.lang.Boolean, values=[true, false]}"),
                    ("OPEN", "BooleanProperty", "BooleanProperty{name=open, clazz=class java.lang.Boolean, values=[true, false]}"),
                    ("HAS_BOTTLE_0", "BooleanProperty", "BooleanProperty{name=has_bottle_0, clazz=class java.lang.Boolean, values=[true, false]}"),
                    ("HALF", "EnumProperty", "EnumProperty{name=half, clazz=class net.minecraft.world.level.block.state.properties.Half, values=[top, bottom]}"),
                    ("DOUBLE_BLOCK_HALF", "EnumProperty", "EnumProperty{name=half, clazz=class net.minecraft.world.level.block.state.properties.DoubleBlockHalf, values=[upper, lower]}"),
                ] {
                    let class = format!("{package}/{class}");
                    let desc = format!("L{class};");
                    let mut get = || {
                        env.call_static_method(&owner, format!("$decaf$get${field}"), format!("(){desc}"), &[])
                            .and_then(|v| v.l())
                            .map_err(|_| crate::java_error(env))
                    };
                    let object = get()?;
                    let again = get()?;
                    assert!(env.is_same_object(&object, &again).unwrap());
                    assert!(env.is_instance_of(&object, &class).unwrap());
                    assert!(env.is_instance_of(&object, format!("{package}/Property")).unwrap());
                    for other in previous.iter().chain(&held) {
                        assert!(!env.is_same_object(&object, other).unwrap());
                    }
                    let result = env
                        .call_method(&object, "toString", "()Ljava/lang/String;", &[])
                        .and_then(|v| v.l())
                        .map_err(|_| crate::java_error(env))?;
                    let actual: String = env.get_string((&result).into()).unwrap().into();
                    assert_eq!(actual, text);
                    assert!(env.call_method(&object, "equals", "(Ljava/lang/Object;)Z", &[JValue::Object(&again)])
                        .and_then(|v| v.z()).map_err(|_| crate::java_error(env))?);
                    with(|s| {
                        let value = s.decode_value(env, &object, &desc).ok().unwrap();
                        let id = s.handles.id(&value).unwrap();
                        assert!(s.session_pins.contains_key(&id));
                        let erased = s.encode_value(env, value, "Ljava/lang/Object;").ok().unwrap();
                        assert!(env.is_same_object(&object, &erased).unwrap());
                        let marker = Value::Ref(Some(format!("property/BlockStateProperties.{field}")));
                        let string = s.encode_value(env, marker, "Ljava/lang/Object;").ok().unwrap();
                        assert!(env.is_instance_of(&string, "java/lang/String").unwrap());
                    });
                    held.push(env.new_global_ref(&object).unwrap());
                }
                assert_eq!(with(|s| s.backend.host().unknown_host_call_count()), 0);
                // Exercise the generated getters in both directions. The
                // target field name can differ from the requested name.
                for (block, field, source, class) in [
                    ("HorizontalDirectionalBlock", "FACING", "HORIZONTAL_FACING", "EnumProperty"),
                    ("CrossCollisionBlock", "NORTH", "NORTH", "BooleanProperty"),
                    ("CrossCollisionBlock", "EAST", "EAST", "BooleanProperty"),
                    ("CrossCollisionBlock", "SOUTH", "SOUTH", "BooleanProperty"),
                    ("CrossCollisionBlock", "WEST", "WEST", "BooleanProperty"),
                    ("WallBlock", "UP", "UP", "BooleanProperty"),
                    ("WallBlock", "NORTH", "NORTH_WALL", "EnumProperty"),
                    ("WallBlock", "EAST", "EAST_WALL", "EnumProperty"),
                    ("WallBlock", "WEST", "WEST_WALL", "EnumProperty"),
                    ("WallBlock", "SOUTH", "SOUTH_WALL", "EnumProperty"),
                    ("WallBlock", "WATERLOGGED", "WATERLOGGED", "BooleanProperty"),
                ] {
                    let desc = format!("()L{package}/{class};");
                    let alias_owner = format!("net/minecraft/world/level/block/{block}");
                    let mut read = |class: &str, name: &str| {
                        env.call_static_method(class, format!("$decaf$get${name}"), &desc, &[])
                            .and_then(|v| v.l())
                            .map_err(|_| crate::java_error(env))
                    };
                    let from_block = read(&alias_owner, field)?;
                    let from_properties = read(&owner, source)?;
                    let repeated = read(&alias_owner, field)?;
                    assert!(!from_block.is_null());
                    assert!(env.is_same_object(&from_block, &from_properties).unwrap());
                    assert!(env.is_same_object(&from_block, &repeated).unwrap());
                    for old in &previous {
                        assert!(!env.is_same_object(&from_block, old).unwrap());
                    }
                    if !matches!(source, "HORIZONTAL_FACING" | "WATERLOGGED") {
                        held.push(env.new_global_ref(&from_block).unwrap());
                    }
                }
                assert_eq!(with(|s| s.backend.host().unknown_host_call_count()), 0);
                // Property.hashCode uses a Class hash. No identity hash or
                // key-derived substitute is valid here.
                for object in &held {
                    assert!(env.call_method(object, "hashCode", "()I", &[]).is_err());
                    let error = crate::java_error(env);
                    assert!(error.contains("counted opaque result"), "{error}");
                }
                assert_eq!(with(|s| s.backend.host().unknown_host_call_count()), held.len());
                with(|s| {
                    let hash = route(&format!("{package}/Property"), "hashCode", "()I", RouteKind::Virtual);
                    let route = s.routes.link(hash).unwrap();
                    for object in &held {
                        let value = s.decode_value(env, object.as_obj(), "Ljava/lang/Object;").ok().unwrap();
                        let recv = s.handles.id(&value).unwrap();
                        assert!(matches!(lanes::invoke(s, None, route, recv, []), Err(Fail::Counted)));
                    }
                });
                assert_eq!(with(|s| s.backend.host().unknown_host_call_count()), 2 * held.len());
                // These have no verified exact identity, even with the domain of DUSTED.
                for field in ["AGE_7", "DRIED_GHAST_HYDRATION_LEVELS"] {
                    assert!(env.call_static_method(&owner, format!("$decaf$get${field}"), format!("()L{package}/IntegerProperty;"), &[]).is_err());
                    let error = crate::java_error(env);
                    assert!(error.contains("no shim class"), "{error}");
                }
                previous = held;
                Ok(())
            })
            .unwrap();
        }
        drop(previous);
        attachment.detach().unwrap();
        // SAFETY: both sessions have closed and the owner detached.
        unsafe { vm.destroy() }.unwrap();
        std::fs::remove_dir_all(out).unwrap();
    }

    #[test]
    #[ignore = "requires pinned DECAF_MODMETA_SHIMS, DECAF_FABRIC_API_JAR, DECAF_SCAN_LIBS_CP and DECAF_FABRIC_CP"]
    fn transfer_sessions() {
        let dir = PathBuf::from(std::env::var_os("DECAF_MODMETA_SHIMS").unwrap());
        let Some((vm, out)) = bridge_fixture_with_shims("transfer_sessions", Some(&dir)) else {
            return;
        };
        let api = std::env::var_os("DECAF_FABRIC_API_JAR").unwrap();
        let mut archive = zip::ZipArchive::new(std::fs::File::open(api).unwrap()).unwrap();
        let mut paths = Vec::new();
        for id in [
            "fabric-api-base",
            "fabric-api-lookup-api-v1",
            "fabric-transfer-api-v1",
        ] {
            let (file, sha) = &crate::fabric_api_audit::audit().modules[id];
            let mut member = archive.by_name(&format!("META-INF/jars/{file}")).unwrap();
            let path = out.join(file);
            std::io::copy(&mut member, &mut std::fs::File::create(&path).unwrap()).unwrap();
            let digest = crate::file_digest::hash(std::fs::File::open(&path).unwrap()).unwrap();
            assert_eq!(
                &digest
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect::<String>(),
                sha
            );
            paths.push(path.to_str().unwrap().to_owned());
        }
        let mut attachment = vm.attach().unwrap();
        // SAFETY: all JNI references stay within this attachment.
        let mut env = unsafe { attachment.raw_env() };
        crate::sandbox::register(&mut env).unwrap();
        for iteration in 0..3 {
            if iteration == 2 {
                // The selected modules are intact, but the classpath winner is not.
                use std::io::Write;
                let path = out.join("shadow.jar");
                let mut jar = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
                jar.start_file(
                    "net/fabricmc/fabric/api/transfer/v1/item/ItemStorage.class",
                    zip::write::SimpleFileOptions::default(),
                )
                .unwrap();
                jar.write_all(b"wrong input").unwrap();
                jar.finish().unwrap();
                paths.insert(0, path.to_str().unwrap().to_owned());
            }
            super::super::scope(&mut env, |env| {
                let file = dir.join("facts.txt");
                let path = file.to_str().unwrap();
                let facts = Facts::read(path)?;
                let _session = install(State::try_new(StdHost::with_counted_history(), facts)?);
                let jars = crate::jstrings(env, &paths)?;
                let facts = env.new_string(path).map_err(|e| e.to_string())?;
                env.call_static_method(
                    "decaf/rt/fabric/TransferSessions",
                    "run",
                    "([Ljava/lang/String;Ljava/lang/String;I)V",
                    &[
                        JValue::Object(&jars),
                        JValue::Object(&facts),
                        JValue::Int(iteration),
                    ],
                )
                .map_err(|_| crate::java_error(env))?;
                with(|state| {
                    assert_eq!(state.backend.host().unknown_host_call_count(), 0);
                    assert!(state.session_pins.keys().all(|&id| {
                        let value = state.handles.get(id).unwrap();
                        !state.is_bound_color_record(value)
                    }));
                });
                Ok(())
            })
            .unwrap();
        }
        attachment.detach().unwrap();
        // SAFETY: all three sessions have closed and the owner detached.
        unsafe { vm.destroy() }.unwrap();
        std::fs::remove_dir_all(out).unwrap();
    }

    #[test]
    fn vanilla_entity_type_requires_verified_facts() {
        let mut facts = Facts::default();
        facts.insert_class("net/minecraft/world/entity/EntityType", Shim::default());
        facts.set_full_surface_digest(
            "c7d02f8d9c00c8cf17c54e7efd5bc67dc18f331bb140c76a0ae6fe20b8ec44cd",
        );
        let mut state = State::new(StdHost::with_counted_history(), facts);
        let field = route(
            "net/minecraft/world/entity/EntityTypes",
            "FROG",
            "Lnet/minecraft/world/entity/EntityType;",
            RouteKind::StaticField,
        );
        let value = state.backend.host().get_static(&field.member).unwrap();
        let Value::Host(handle) = &value else {
            panic!("missing entity type")
        };
        assert!(handle.is_vanilla_entity_type());
        assert!(state.exact_shim_class(handle).is_none());
        assert!(!state.verified_entity_type(handle));
        assert!(!state.should_session_pin(&value));
    }

    #[test]
    fn entity_settings_exclude_inherited_object_methods() {
        use super::super::entity_setting_getter;
        assert!(!entity_setting_getter("hashCode", "()I"));
        assert!(!entity_setting_getter("getWidth", "()I"));
        assert!(!entity_setting_getter("canSummon", "(I)Z"));
        assert!(entity_setting_getter("canSummon", "()Z"));
        assert!(entity_setting_getter("clientTrackingRange", "()I"));
        assert!(entity_setting_getter("getWidth", "()F"));
    }

    #[test]
    fn registry_builders_need_the_pinned_surface_and_their_own_kind() {
        let class = super::super::REGISTRY_BUILDER;
        let mut facts = Facts::default();
        facts.insert_class(class, Shim::default());
        facts.set_full_surface_digest(
            "c7d02f8d9c00c8cf17c54e7efd5bc67dc18f331bb140c76a0ae6fe20b8ec44cd",
        );
        let mut state = State::new(StdHost::with_counted_history(), facts);
        for kind in [HostKind::RegistryBuilder, HostKind::JarObject] {
            let handle = HostRef::new(kind, format!("{class}#1"));
            assert_eq!(handle.class(), Some(class), "{kind:?}");
            assert!(state.exact_shim_class(&handle).is_none(), "{kind:?}");
            assert!(!state.should_session_pin(&Value::Host(handle)), "{kind:?}");
        }
    }

    /// The combined client pack's LithostitchedFabric and TerraBlenderFabric:
    /// `FabricRegistryBuilder.create(key).buildAndRegister()` inside `main`.
    #[test]
    #[ignore = "requires pinned Fabric DECAF_MODMETA_SHIMS and DECAF_SCAN_LIBS_CP"]
    fn registry_builder_crosses_as_its_exact_class() {
        const KEY: &str = "Lnet/minecraft/resources/ResourceKey;";
        const ID: &str = "Lnet/minecraft/resources/Identifier;";
        let builder_class = super::super::REGISTRY_BUILDER;
        let dir = PathBuf::from(std::env::var_os("DECAF_MODMETA_SHIMS").unwrap());
        let Some((vm, out)) =
            bridge_fixture_with_shims("registry_builder_crosses_as_its_exact_class", Some(&dir))
        else {
            return;
        };
        let mut attachment = vm.attach().unwrap();
        // SAFETY: all JNI references stay within this attachment.
        let mut env = unsafe { attachment.raw_env() };
        crate::sandbox::register(&mut env).unwrap();
        super::super::scope(&mut env, |env| {
            let facts = Facts::read(dir.join("facts.txt").to_str().unwrap())?;
            let _session = install(State::try_new(StdHost::with_counted_history(), facts)?);
            let key = with(|s| {
                let host = s.backend.host();
                let id = host
                    .invoke(
                        &route(
                            "net/minecraft/resources/Identifier",
                            "fromNamespaceAndPath",
                            &format!("(Ljava/lang/String;Ljava/lang/String;){ID}"),
                            RouteKind::Static,
                        )
                        .member,
                        &[
                            Value::Ref(Some("lithostitched".into())),
                            Value::Ref(Some("modifier_type".into())),
                        ],
                    )
                    .unwrap();
                host.invoke(
                    &route(
                        "net/minecraft/resources/ResourceKey",
                        "createRegistryKey",
                        &format!("({ID}){KEY}"),
                        RouteKind::Static,
                    )
                    .member,
                    &[id],
                )
                .unwrap()
            });
            let key = super::super::java_for_or_why(env, key, KEY)?;
            let create = |env: &mut JNIEnv<'_>| {
                let made = env
                    .call_static_method(
                        builder_class,
                        "create",
                        format!("({KEY})L{builder_class};"),
                        &[JValue::Object(key.as_obj())],
                    )
                    .and_then(|v| v.l())
                    .map_err(|_| crate::java_error(env))?;
                env.new_global_ref(&made).map_err(|e| e.to_string())
            };
            let build = |env: &mut JNIEnv<'_>, builder: &JObject<'_>| {
                let made = env
                    .call_method(
                        builder,
                        "buildAndRegister",
                        "()Lnet/minecraft/core/WritableRegistry;",
                        &[],
                    )
                    .and_then(|v| v.l())
                    .map_err(|_| crate::java_error(env))?;
                env.new_global_ref(&made).map_err(|e| e.to_string())
            };
            let builder = create(env)?;
            assert!(env.is_instance_of(&builder, builder_class).unwrap());
            assert_eq!(with(|s| s.unknown_count()), 0);
            // No loader proved the delayed freeze yet: the root may be frozen.
            let closed = build(env, builder.as_obj())?;
            assert!(is_placeholder(env, closed.as_obj()));
            assert_eq!(with(|s| s.unknown_count()), 1);
            with(|s| s.open_entity_types_for_test());
            let registry = build(env, builder.as_obj())?;
            assert!(!is_placeholder(env, registry.as_obj()));
            assert!(
                env.is_instance_of(&registry, "net/minecraft/core/MappedRegistry")
                    .unwrap()
            );
            assert_eq!(with(|s| s.unknown_count()), 1);
            // Java throws for the id the root has now.
            let again = build(env, builder.as_obj())?;
            assert!(is_placeholder(env, again.as_obj()));
            assert_eq!(with(|s| s.unknown_count()), 2);
            // `attribute(null)` throws in Java. The builder is not handed back for it.
            let attribute = env
                .call_method(
                    &builder,
                    "attribute",
                    format!(
                        "(Lnet/fabricmc/fabric/api/event/registry/RegistryAttribute;)L{builder_class};"
                    ),
                    &[JValue::Object(&JObject::null())],
                )
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            assert!(is_placeholder(env, &attribute));
            assert!(!is_placeholder(env, builder.as_obj()));
            assert_eq!(with(|s| s.unknown_count()), 3);
            Ok(())
        })
        .unwrap();
        attachment.detach().unwrap();
        // SAFETY: the scope joined its reaper and the owner detached.
        unsafe { vm.destroy() }.unwrap();
        std::fs::remove_dir_all(out).unwrap();
    }

    #[test]
    fn food_builders_are_not_enabled_by_custom_routes_or_rebuilt_keys() {
        let class = super::super::CONSUMABLE_BUILDER;
        let mut facts = Facts::default();
        facts.insert_class(class, Shim::default());
        let mut state = State::new(StdHost::with_counted_history(), facts);
        let forged = HostRef::new(HostKind::JarObject, format!("{class}#1"));
        assert!(state.exact_shim_class(&forged).is_none());
        let table = super::super::routes::Routes::from_table([route(
            "net/minecraft/world/item/component/Consumables",
            "defaultFood",
            "()Lnet/minecraft/world/item/component/Consumable$Builder;",
            RouteKind::Static,
        )])
        .unwrap();
        assert!(!table.get(0).unwrap().food_declaration);
    }

    #[test]
    #[ignore = "requires pinned Fabric DECAF_MODMETA_SHIMS and DECAF_SCAN_LIBS_CP"]
    fn vanilla_entity_type_selection_at_set_construction() {
        use horizon_native_java::{GameMixins, LaunchMixinDecisions, Selection};

        const TYPES: &str = "net/minecraft/world/entity/EntityTypes";
        const REGISTRIES: &str = "net/minecraft/core/registries/BuiltInRegistries";
        const DESC: &str = "Lnet/minecraft/world/entity/EntityType;";
        let dir = PathBuf::from(std::env::var_os("DECAF_MODMETA_SHIMS").unwrap());
        let Some((vm, out)) = bridge_fixture_with_shims(
            "vanilla_entity_type_selection_at_set_construction",
            Some(&dir),
        ) else {
            return;
        };
        let mut attachment = vm.attach().unwrap();
        // SAFETY: all JNI references stay within this attachment.
        let mut env = unsafe { attachment.raw_env() };
        crate::sandbox::register(&mut env).unwrap();
        for (types, registries) in [(Some(0), Some(0)), (Some(0), Some(1)), (None, None)] {
            super::super::scope(&mut env, |env| {
                let facts = Facts::read(dir.join("facts.txt").to_str().unwrap())?;
                let _session = install(State::try_new(StdHost::with_counted_history(), facts)?);
                with(|s| {
                    let host = s.backend.host();
                    let selected = match registries {
                        None => GameMixins::Pending,
                        Some(0) => {
                            host.set_launch_mixin_decisions(LaunchMixinDecisions::default());
                            GameMixins::Selected(Default::default())
                        }
                        Some(_) => {
                            let edit = "demo/RegistryEdit";
                            host.set_launch_mixin_decisions(
                                LaunchMixinDecisions::parse(&[format!("{edit}\t1\t{REGISTRIES}")])
                                    .unwrap(),
                            );
                            let rows = [(edit.to_owned(), [REGISTRIES.to_owned()].into())].into();
                            GameMixins::Selected(Selection::build(&rows, vec![], &|_| None).into())
                        }
                    };
                    host.install_game_mixins(selected);
                    assert_eq!(host.entity_mixins(TYPES).map(<[_]>::len), types);
                    assert_eq!(host.entity_mixins(REGISTRIES).map(<[_]>::len), registries);
                });
                // ServerCore's BreedingCap initializer evaluates the map key first,
                // then constructs Set.of(TADPOLE, FROG) for the value.
                let mut read = |field: &str| {
                    env.call_static_method(
                        TYPES,
                        format!("$decaf$get${field}"),
                        format!("(){DESC}"),
                        &[],
                    )
                    .and_then(|v| v.l())
                    .map_err(|_| crate::java_error(env))
                };
                let key = read("FROG")?;
                let tadpole = read("TADPOLE")?;
                let frog = read("FROG")?;
                let blocked = registries != Some(0);
                for object in [&key, &tadpole, &frog] {
                    assert_eq!(is_placeholder(env, object), blocked);
                }
                let set = env.call_static_method(
                    "java/util/Set",
                    "of",
                    "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/util/Set;",
                    &[JValue::Object(&tadpole), JValue::Object(&frog)],
                );
                if blocked {
                    assert!(set.is_err());
                    let why = crate::java_error(env);
                    assert!(
                        why.contains("java/lang/Object#equals(Ljava/lang/Object;)Z")
                            && why.contains(&format!("{TYPES}#TADPOLE{DESC}")),
                        "{why}"
                    );
                } else {
                    let set = set
                        .and_then(|v| v.l())
                        .map_err(|_| crate::java_error(env))?;
                    assert_eq!(
                        env.call_method(&set, "size", "()I", &[])
                            .unwrap()
                            .i()
                            .unwrap(),
                        2
                    );
                    assert!(env.is_same_object(&key, &frog).unwrap());
                }
                with(|s| {
                    let host = s.backend.host();
                    if blocked {
                        assert_eq!(
                            host.unknown_host_calls(),
                            [
                                (format!("{TYPES}#FROG{DESC}"), 2),
                                (format!("{TYPES}#TADPOLE{DESC}"), 1),
                            ]
                        );
                    } else {
                        assert_eq!(host.unknown_host_call_count(), 0);
                    }
                    // Equality consumes an already counted value.
                    assert!(s.refusals.is_empty());
                });
                Ok(())
            })
            .unwrap();
        }
        attachment.detach().unwrap();
        // SAFETY: all three sessions have closed and the owner detached.
        unsafe { vm.destroy() }.unwrap();
        std::fs::remove_dir_all(out).unwrap();
    }

    /// ServerCore's `BreedingCap` initializer under edited registries, on each side. A side's two
    /// sessions differ only in whether an earlier `Bootstrap.bootStrap` call is excluded. The key
    /// stays unknown in all: the 26.3 registry answers `minecraft:pig` for FROG under such an edit.
    #[test]
    #[ignore = "requires pinned Fabric DECAF_MODMETA_SHIMS and DECAF_SCAN_LIBS_CP"]
    fn edited_registry_entity_constants_at_set_construction() {
        use horizon_native_java::{GameMixins, LaunchMixinDecisions, PackScan, Selection};

        const TYPES: &str = "net/minecraft/world/entity/EntityTypes";
        const TYPE: &str = "net/minecraft/world/entity/EntityType";
        const MAPPED: &str = "net/minecraft/core/MappedRegistry";
        const DESC: &str = "Lnet/minecraft/world/entity/EntityType;";
        const GET_KEY: &str =
            "(Lnet/minecraft/world/entity/EntityType;)Lnet/minecraft/resources/Identifier;";
        let dir = PathBuf::from(std::env::var_os("DECAF_MODMETA_SHIMS").unwrap());
        let Some((vm, out)) = bridge_fixture_with_shims(
            "edited_registry_entity_constants_at_set_construction",
            Some(&dir),
        ) else {
            return;
        };
        let mut attachment = vm.attach().unwrap();
        // SAFETY: all JNI references stay within this attachment.
        let mut env = unsafe { attachment.raw_env() };
        crate::sandbox::register(&mut env).unwrap();
        for (side, proven) in [
            ("SERVER", true),
            ("SERVER", false),
            ("CLIENT", true),
            ("CLIENT", false),
        ] {
            super::super::scope(&mut env, |env| {
                let facts = Facts::read(dir.join("facts.txt").to_str().unwrap())?;
                let host = StdHost::with_counted_history().with_environment_type(side);
                let _session = install(State::try_new(host, facts)?);
                with(|s| {
                    let edit = "demo/RegistryEdit";
                    let host = s.backend.host();
                    host.set_launch_mixin_decisions(
                        LaunchMixinDecisions::parse(&[format!("{edit}\t1\t{MAPPED}")]).unwrap(),
                    );
                    let rows = [(edit.to_owned(), [MAPPED.to_owned()].into())].into();
                    let mut selection = Selection::build(&rows, vec![], &|_| None);
                    let mut scan = PackScan::new(Vec::new());
                    if proven {
                        scan.add("demo/not-a-class", b"");
                    }
                    assert_eq!(selection.prove_bootstrap(&scan).is_ok(), proven);
                    host.install_game_mixins(GameMixins::Selected(selection.into()));
                    // As the loader does before a `main` entrypoint. A server ignores it.
                    host.begin_client_entrypoints();
                });
                let mut read = |field: &str| {
                    env.call_static_method(
                        TYPES,
                        format!("$decaf$get${field}"),
                        format!("(){DESC}"),
                        &[],
                    )
                    .and_then(|v| v.l())
                    .map_err(|_| crate::java_error(env))
                };
                let key = read("FROG")?;
                let tadpole = read("TADPOLE")?;
                let frog = read("FROG")?;
                for object in [&key, &tadpole, &frog] {
                    assert_eq!(is_placeholder(env, object), !proven);
                }
                let set = env.call_static_method(
                    "java/util/Set",
                    "of",
                    "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/util/Set;",
                    &[JValue::Object(&tadpole), JValue::Object(&frog)],
                );
                if !proven {
                    assert!(set.is_err());
                    let why = crate::java_error(env);
                    assert!(why.contains(&format!("{TYPES}#TADPOLE{DESC}")), "{why}");
                    return Ok(());
                }
                let set = set
                    .and_then(|v| v.l())
                    .map_err(|_| crate::java_error(env))?;
                let size = env.call_method(&set, "size", "()I", &[]).unwrap();
                assert_eq!(size.i().unwrap(), 2);
                let map = env
                    .call_static_method(
                        "java/util/Map",
                        "of",
                        "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/util/Map;",
                        &[JValue::Object(&key), JValue::Object(&set)],
                    )
                    .and_then(|v| v.l())
                    .map_err(|_| crate::java_error(env))?;
                let types = env
                    .call_method(
                        &map,
                        "get",
                        "(Ljava/lang/Object;)Ljava/lang/Object;",
                        &[JValue::Object(&frog)],
                    )
                    .and_then(|v| v.l())
                    .map_err(|_| crate::java_error(env))?;
                assert!(env.is_same_object(&types, &set).unwrap());
                assert!(env.is_same_object(&key, &frog).unwrap());
                assert!(!env.is_same_object(&tadpole, &frog).unwrap());
                with(|s| assert_eq!(s.backend.host().unknown_host_call_count(), 0));

                let id = env
                    .call_static_method(TYPE, "getKey", GET_KEY, &[JValue::Object(&frog)])
                    .and_then(|v| v.l())
                    .map_err(|_| crate::java_error(env))?;
                assert!(is_placeholder(env, &id));
                with(|s| {
                    assert_eq!(
                        s.backend.host().unknown_host_calls(),
                        [(format!("{TYPE}#getKey{GET_KEY}"), 1)]
                    );
                    assert!(s.refusals.is_empty());
                });
                Ok(())
            })
            .unwrap();
        }
        attachment.detach().unwrap();
        // SAFETY: both sessions have closed and the owner detached.
        unsafe { vm.destroy() }.unwrap();
        std::fs::remove_dir_all(out).unwrap();
    }

    #[test]
    #[ignore = "requires pinned Fabric DECAF_MODMETA_SHIMS and DECAF_SCAN_LIBS_CP"]
    fn vanilla_entity_type_identity() {
        let dir = PathBuf::from(std::env::var_os("DECAF_MODMETA_SHIMS").unwrap());
        let Some((vm, out)) = bridge_fixture_with_shims("vanilla_entity_type_identity", Some(&dir))
        else {
            return;
        };
        let mut attachment = vm.attach().unwrap();
        // SAFETY: all JNI references stay within this attachment.
        let mut env = unsafe { attachment.raw_env() };
        crate::sandbox::register(&mut env).unwrap();
        let mut previous = Vec::<jni::objects::GlobalRef>::new();
        for early in [false, true] {
            let (key, location) = super::super::scope(&mut env, |env| {
                let facts = Facts::read(dir.join("facts.txt").to_str().unwrap())?;
                let _session = install(State::try_new(StdHost::with_counted_history(), facts)?);
                let types = "net/minecraft/world/entity/EntityTypes";
                let desc = "Lnet/minecraft/world/entity/EntityType;";
                // The first crossing is erased to Object by Optional.get().
                let registry = env
                    .call_static_method(
                        "net/minecraft/core/registries/BuiltInRegistries",
                        "$decaf$get$ENTITY_TYPE",
                        "()Lnet/minecraft/core/DefaultedRegistry;",
                        &[],
                    )
                    .and_then(|v| v.l())
                    .map_err(|_| crate::java_error(env))?;
                let name = env.new_string("minecraft:frog").unwrap();
                let id = env
                    .call_static_method(
                        "net/minecraft/resources/Identifier",
                        "parse",
                        "(Ljava/lang/String;)Lnet/minecraft/resources/Identifier;",
                        &[JValue::Object(&name)],
                    )
                    .and_then(|v| v.l())
                    .map_err(|_| crate::java_error(env))?;
                let registry_key = env.call_static_method(
                    "net/minecraft/core/registries/Registries", "$decaf$get$ENTITY_TYPE",
                    "()Lnet/minecraft/resources/ResourceKey;", &[],
                ).and_then(|v| v.l()).map_err(|_| crate::java_error(env))?;
                let key_class = "net/minecraft/resources/ResourceKey";
                let create = horizon_native_java::hotspot_api::RESOURCE_KEY_CREATE;
                if early {
                    with(|s| s.backend.host().set_resource_key_pre_launch(true));
                    let stale = env.call_static_method(key_class, "create", create,
                        &[JValue::Object(&registry_key), JValue::Object(&id)])
                        .and_then(|v| v.l()).map_err(|_| crate::java_error(env))?;
                    let weak = env.new_weak_ref(&stale).unwrap().unwrap();
                    env.delete_local_ref(stale).unwrap();
                    env.call_static_method("java/lang/System", "gc", "()V", &[]).unwrap();
                    assert!(weak.is_garbage_collected(env).unwrap());
                    let first = env.call_static_method(
                        "net/minecraft/resources/Identifier", "parse",
                        "(Ljava/lang/String;)Lnet/minecraft/resources/Identifier;", &[JValue::Object(&name)],
                    ).and_then(|v| v.l()).map_err(|_| crate::java_error(env))?;
                    let live = env.call_static_method(key_class, "create", create,
                        &[JValue::Object(&registry_key), JValue::Object(&first)])
                        .and_then(|v| v.l()).map_err(|_| crate::java_error(env))?;
                    with(|s| {
                        s.backend.host().set_resource_key_pre_launch(false);
                        s.promote_static_keys(env).unwrap();
                    });
                    let winner = env.call_static_method(
                        "net/minecraft/world/entity/EntityTypeIds", "$decaf$get$FROG",
                        "()Lnet/minecraft/resources/ResourceKey;", &[],
                    ).and_then(|v| v.l()).map_err(|_| crate::java_error(env))?;
                    assert!(env.is_same_object(&live, &winner).unwrap());
                    let loc = env.call_method(&winner, "identifier", "()Lnet/minecraft/resources/Identifier;", &[])
                        .and_then(|v| v.l()).map_err(|_| crate::java_error(env))?;
                    assert!(env.is_same_object(&loc, &first).unwrap());
                    for local in [live, winner, first, loc] {
                        env.delete_local_ref(local).unwrap();
                    }
                    env.call_static_method("java/lang/System", "gc", "()V", &[]).unwrap();
                }
                let optional = env
                    .call_method(
                        &registry,
                        "getOptional",
                        "(Lnet/minecraft/resources/Identifier;)Ljava/util/Optional;",
                        &[JValue::Object(&id)],
                    )
                    .and_then(|v| v.l())
                    .map_err(|_| crate::java_error(env))?;
                let erased = env
                    .call_method(&optional, "get", "()Ljava/lang/Object;", &[])
                    .and_then(|v| v.l())
                    .map_err(|_| crate::java_error(env))?;
                let mut read = |field: &str| {
                    env.call_static_method(
                        types,
                        format!("$decaf$get${field}"),
                        format!("(){desc}"),
                        &[],
                    )
                    .and_then(|v| v.l())
                    .map_err(|_| crate::java_error(env))
                };
                let frog = read("FROG")?;
                let tadpole = read("TADPOLE")?;
                let again = read("FROG")?;
                assert!(env.is_same_object(&frog, &erased).unwrap());
                assert!(env.is_same_object(&frog, &again).unwrap());
                assert!(!env.is_same_object(&frog, &tadpole).unwrap());
                // Reopen through the scalar factory before any reverse lookup.
                // Compare the boxed and scalar getKey results with that location.
                let reverse = "(Ljava/lang/Object;)Lnet/minecraft/resources/Identifier;";
                let (factory, get, [parent, late, reg, entity]) = with(|s| {
                    let handles = [&registry_key, &id, &registry, &frog].map(|obj| {
                        let value = s.decode_value(env, obj, "Ljava/lang/Object;").unwrap();
                        s.handles.id(&value).unwrap()
                    });
                    (s.routes.declared(key_class, "create", create).unwrap(),
                     s.routes.declared("net/minecraft/core/Registry", "getKey", reverse).unwrap(), handles)
                });
                let key = env.call_static_method("decaf/rt/Bridge", "object2", "(IJJJ)Ljava/lang/Object;",
                    &[JValue::Int(factory), JValue::Long(0), JValue::Long(parent), JValue::Long(late)])
                    .and_then(|v| v.l()).map_err(|_| crate::java_error(env))?;
                let location = env.call_method(&key, "identifier", "()Lnet/minecraft/resources/Identifier;", &[])
                    .and_then(|v| v.l()).map_err(|_| crate::java_error(env))?;
                let boxed = env.call_method(&registry, "getKey", reverse, &[JValue::Object(&frog)])
                    .and_then(|v| v.l()).map_err(|_| crate::java_error(env))?;
                let scalar = env.call_static_method("decaf/rt/Bridge", "object1", "(IJJ)Ljava/lang/Object;",
                    &[JValue::Int(get), JValue::Long(reg), JValue::Long(entity)])
                    .and_then(|v| v.l()).map_err(|_| crate::java_error(env))?;
                assert!(!env.is_same_object(&location, &id).unwrap());
                assert!(env.is_same_object(&location, &boxed).unwrap());
                assert!(env.is_same_object(&location, &scalar).unwrap());
                let weak = (env.new_weak_ref(&key).unwrap().unwrap(),
                            env.new_weak_ref(&location).unwrap().unwrap());
                for local in [key, location, boxed, scalar] {
                    env.delete_local_ref(local).unwrap();
                }
                env.call_static_method("java/lang/System", "gc", "()V", &[]).unwrap();
                assert!(!weak.0.is_garbage_collected(env).unwrap());
                assert!(!weak.1.is_garbage_collected(env).unwrap());
                // The model allocator also produces non-vanilla EntityTypes.
                // These use canonical decimal object numbers, distinct from
                // Java-origin handles, and must retain their builder state.
                let category = env.get_static_field(
                    "net/minecraft/world/entity/MobCategory", "MISC",
                    "Lnet/minecraft/world/entity/MobCategory;",
                ).and_then(|v| v.l()).map_err(|_| crate::java_error(env))?;
                let builder = env.call_static_method(
                    "net/minecraft/world/entity/EntityType$Builder",
                    "createNothing",
                    "(Lnet/minecraft/world/entity/MobCategory;)Lnet/minecraft/world/entity/EntityType$Builder;",
                    &[JValue::Object(&category)],
                ).and_then(|v| v.l()).map_err(|_| crate::java_error(env))?;
                let path = env.new_string("example:sample").unwrap();
                let custom_id = env.call_static_method(
                    "net/minecraft/resources/Identifier", "parse",
                    "(Ljava/lang/String;)Lnet/minecraft/resources/Identifier;",
                    &[JValue::Object(&path)],
                ).and_then(|v| v.l()).map_err(|_| crate::java_error(env))?;
                let custom_key = env.call_static_method(
                    "net/minecraft/resources/ResourceKey", "create",
                    "(Lnet/minecraft/resources/ResourceKey;Lnet/minecraft/resources/Identifier;)Lnet/minecraft/resources/ResourceKey;",
                    &[JValue::Object(&registry_key), JValue::Object(&custom_id)],
                ).and_then(|v| v.l()).map_err(|_| crate::java_error(env))?;
                let built = env.call_method(
                    &builder, "build",
                    "(Lnet/minecraft/resources/ResourceKey;)Lnet/minecraft/world/entity/EntityType;",
                    &[JValue::Object(&custom_key)],
                ).and_then(|v| v.l()).map_err(|_| crate::java_error(env))?;
                assert!(!env.is_same_object(&built, &frog).unwrap());
                assert!(env.is_instance_of(&built, "decaf/rt/UnknownClassCarrier").unwrap());
                with(|s| {
                    let value = s.decode_value(env, &built, desc).unwrap();
                    let Value::Host(h) = &value else {panic!("missing built entity type")};
                    assert!(s.backend.host().is_built_entity_type(h));
                    assert!(!h.is_vanilla_entity_type());
                    let forged = Value::Host(HostRef::new(h.kind(), h.key()));
                    for target in [desc, "Ljava/lang/Object;"] {
                        assert!(matches!(s.encode_value(env, forged.clone(), target), Err(Fail::Refuse(_))));
                        let same = s.encode_value(env, value.clone(), target).unwrap();
                        assert!(env.is_same_object(&built, same).unwrap());
                    }
                });
                let set = env
                    .call_static_method(
                        "java/util/Set",
                        "of",
                        "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/util/Set;",
                        &[JValue::Object(&tadpole), JValue::Object(&again)],
                    )
                    .and_then(|v| v.l())
                    .map_err(|_| crate::java_error(env))?;
                assert_eq!(
                    env.call_method(&set, "size", "()I", &[])
                        .unwrap()
                        .i()
                        .unwrap(),
                    2
                );
                let mut held = Vec::new();
                for object in [&frog, &tadpole] {
                    assert!(
                        env.is_instance_of(object, "net/minecraft/world/entity/EntityType")
                            .unwrap()
                    );
                    assert!(
                        env.is_instance_of(object, "decaf/rt/UnknownClassCarrier")
                            .unwrap()
                    );
                    let hash = env
                        .call_method(object, "hashCode", "()I", &[])
                        .and_then(|v| v.i())
                        .map_err(|_| crate::java_error(env))?;
                    let identity = env
                        .call_static_method(
                            "java/lang/System",
                            "identityHashCode",
                            "(Ljava/lang/Object;)I",
                            &[JValue::Object(object)],
                        )
                        .unwrap()
                        .i()
                        .unwrap();
                    assert_eq!(hash, identity);
                    with(|s| {
                        let value = s.decode_value(env, object, desc).unwrap();
                        let id = s.handles.id(&value).unwrap();
                        assert!(s.session_pins.contains_key(&id));
                        let Value::Host(h) = value else {
                            panic!("missing entity type")
                        };
                        assert!(s.verified_entity_type(&h));
                        let forged = Value::Host(HostRef::new(h.kind(), h.key()));
                        assert!(!s.should_session_pin(&forged));
                        assert!(matches!(s.encode_value(env, forged.clone(), "Ljava/lang/Object;"), Err(Fail::Refuse(_))));
                        for invalid in [forged, Value::Ref(Some(h.key().to_owned()))] {
                            assert!(matches!(
                                s.encode_value(env, invalid, desc),
                                Err(Fail::Refuse(_))
                            ));
                        }
                    });
                    for old in &previous {
                        assert!(!env.is_same_object(object, old).unwrap());
                        with(|s| {
                            assert!(matches!(
                                s.decode_value(env, old.as_obj(), desc),
                                Err(Fail::Refuse(_))
                            ))
                        });
                    }
                    held.push(env.new_global_ref(object).unwrap());
                }
                previous = held;
                assert_eq!(with(|s| s.backend.host().unknown_host_call_count()), 0);
                // The captured vanilla ids contain no entity settings. A built
                // entity has settings, but the model exposes them only once
                // registered. Check both primitive shapes on both transports.
                let mut counted = 0;
                for object in [&frog, &built] {
                    for (method, signature) in [("canSummon", "()Z"), ("clientTrackingRange", "()I")] {
                        assert!(env.call_method(object, method, signature, &[]).is_err());
                        let error = crate::java_error(env);
                        assert!(error.contains("counted opaque result"), "{error}");
                        counted += 1;
                        with(|s| {
                            assert_eq!(s.backend.host().unknown_host_call_count(), counted);
                            let route = s.routes.declared("net/minecraft/world/entity/EntityType", method, signature).unwrap();
                            let value = s.decode_value(env, object, desc).unwrap();
                            let recv = s.handles.id(&value).unwrap();
                            assert!(matches!(lanes::invoke(s, None, route, recv, []), Err(Fail::Counted)));
                            counted += 1;
                            assert_eq!(s.backend.host().unknown_host_call_count(), counted);
                        });
                    }
                }
                let registered = env.call_static_method(
                    "net/minecraft/core/Registry", "register",
                    "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/Identifier;Ljava/lang/Object;)Ljava/lang/Object;",
                    &[JValue::Object(&registry), JValue::Object(&custom_id), JValue::Object(&built)],
                ).and_then(|v| v.l()).map_err(|_| crate::java_error(env))?;
                assert!(env.is_same_object(&registered, &built).unwrap());
                assert!(env.call_method(&registered, "canSummon", "()Z", &[])
                    .and_then(|v| v.z()).map_err(|_| crate::java_error(env))?);
                assert_eq!(env.call_method(&registered, "clientTrackingRange", "()I", &[])
                    .and_then(|v| v.i()).map_err(|_| crate::java_error(env))?, 5);
                assert_eq!(with(|s| s.backend.host().unknown_host_call_count()), counted);
                assert!(
                    env.call_static_method(
                        "decaf/rt/Carriers",
                        "checkGetClass",
                        "(Ljava/lang/Object;)V",
                        &[JValue::Object(&frog)]
                    )
                    .is_err()
                );
                let error = crate::java_error(env);
                assert!(error.contains("java/lang/Object#getClass"), "{error}");
                assert_eq!(with(|s| s.backend.host().unknown_host_call_count()), counted + 1);
                Ok(weak)
            })
            .unwrap();
            env.call_static_method("java/lang/System", "gc", "()V", &[])
                .unwrap();
            assert!(key.is_garbage_collected(&env).unwrap());
            assert!(location.is_garbage_collected(&env).unwrap());
        }
        drop(previous);
        attachment.detach().unwrap();
        // SAFETY: both sessions have closed and the owner detached.
        unsafe { vm.destroy() }.unwrap();
        std::fs::remove_dir_all(out).unwrap();
    }

    #[test]
    #[ignore = "requires pinned Fabric DECAF_MODMETA_SHIMS and DECAF_SCAN_LIBS_CP"]
    fn food_registration_captures_only_and_refuses_record_observation() {
        let dir = PathBuf::from(std::env::var_os("DECAF_MODMETA_SHIMS").unwrap());
        let Some((vm, out)) = bridge_fixture_with_shims(
            "food_registration_captures_only_and_refuses_record_observation",
            Some(&dir),
        ) else {
            return;
        };
        let mut attachment = vm.attach().unwrap();
        // SAFETY: each JNI object remains within the current attachment.
        let mut env = unsafe { attachment.raw_env() };
        crate::sandbox::register(&mut env).unwrap();
        super::super::scope(&mut env, |env| {
            let facts = Facts::read(dir.join("facts.txt").to_str().unwrap())?;
            let _session = install(State::try_new(StdHost::with_counted_history(), facts)?);
            let food_cls = "net/minecraft/world/food/FoodProperties";
            let food_builder = format!("{food_cls}$Builder");
            let item_cls = "net/minecraft/world/item/Item$Properties";
            let consumer_cls = "net/minecraft/world/item/component/Consumable";
            let factory_cls = "net/minecraft/world/item/component/Consumables";
            let builder_cls = super::super::CONSUMABLE_BUILDER;
            let item = env
                .new_object(item_cls, "()V", &[])
                .map_err(|_| crate::java_error(env))?;
            let builder = env
                .new_object(&food_builder, "()V", &[])
                .map_err(|_| crate::java_error(env))?;
            let mut products = Vec::new();
            for n in [3, 8] {
                let setter = env
                    .call_method(
                        &builder,
                        "nutrition",
                        format!("(I)L{food_builder};"),
                        &[JValue::Int(n)],
                    )
                    .and_then(|v| v.l())
                    .map_err(|_| crate::java_error(env))?;
                assert!(env.is_same_object(&builder, &setter).unwrap());
                let setter = env
                    .call_method(
                        &setter,
                        "saturationModifier",
                        format!("(F)L{food_builder};"),
                        &[JValue::Float(0.3)],
                    )
                    .and_then(|v| v.l())
                    .map_err(|_| crate::java_error(env))?;
                assert!(env.is_same_object(&builder, &setter).unwrap());
                let product = env
                    .call_method(&builder, "build", format!("()L{food_cls};"), &[])
                    .and_then(|v| v.l())
                    .map_err(|_| crate::java_error(env))?;
                assert!(is_placeholder(env, &product));
                products.push(product);
            }
            assert!(!env.is_same_object(&products[0], &products[1]).unwrap());
            let result = env
                .call_method(
                    &item,
                    "food",
                    format!("(L{food_cls};)L{item_cls};"),
                    &[JValue::Object(&products[0])],
                )
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            assert!(env.is_same_object(&item, &result).unwrap());
            // Farmer's Delight apple cider: alwaysEdible with neither number.
            let cider = env
                .new_object(&food_builder, "()V", &[])
                .map_err(|_| crate::java_error(env))?;
            let counted = with(|s| s.unknown_count());
            let setter = env
                .call_method(&cider, "alwaysEdible", format!("()L{food_builder};"), &[])
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            assert!(env.is_same_object(&cider, &setter).unwrap());
            assert_eq!(with(|s| s.unknown_count()), counted);
            let edible = env
                .call_method(&setter, "build", format!("()L{food_cls};"), &[])
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            assert!(is_placeholder(env, &edible));
            assert_eq!(with(|s| s.unknown_count()), counted + 1);
            let edible_item = env
                .new_object(item_cls, "()V", &[])
                .map_err(|_| crate::java_error(env))?;
            let result = env
                .call_method(
                    &edible_item,
                    "food",
                    format!("(L{food_cls};)L{item_cls};"),
                    &[JValue::Object(&edible)],
                )
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            assert!(env.is_same_object(&edible_item, &result).unwrap());
            assert!(
                env.call_method(&edible, "canAlwaysEat", "()Z", &[])
                    .is_err()
            );
            let error = crate::java_error(env);
            assert!(error.contains("FoodProperties$Builder#build"), "{error}");
            let mut consumers = Vec::new();
            for _ in 0..2 {
                let consumer = env
                    .call_static_method(
                        factory_cls,
                        "defaultFood",
                        format!("()L{builder_cls};"),
                        &[],
                    )
                    .and_then(|v| v.l())
                    .map_err(|_| crate::java_error(env))?;
                assert!(!is_placeholder(env, &consumer));
                let cls = env.get_object_class(&consumer).unwrap();
                let expected = env.find_class(builder_cls).unwrap();
                assert!(env.is_same_object(&cls, &expected).unwrap());
                with(|s| {
                    let value = s
                        .decode_value(env, &consumer, &format!("L{builder_cls};"))
                        .ok()
                        .unwrap();
                    let Value::Host(h) = &value else { panic!() };
                    assert!(s.backend.host().owns_consumable_builder(h));
                    let rebuilt = Value::Host(HostRef::new(HostKind::JarObject, h.key()));
                    assert!(matches!(
                        s.encode_value(env, rebuilt, &format!("L{builder_cls};")),
                        Err(Fail::Refuse(_))
                    ));
                    assert!(!s.session_pins.contains_key(&s.handles.id(&value).unwrap()));
                });
                consumers.push(consumer);
            }
            assert!(!env.is_same_object(&consumers[0], &consumers[1]).unwrap());
            let holder = env
                .call_static_method(
                    "net/minecraft/world/effect/MobEffects",
                    "$decaf$get$POISON",
                    "()Lnet/minecraft/core/Holder;",
                    &[],
                )
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            let instance = env
                .new_object(
                    "net/minecraft/world/effect/MobEffectInstance",
                    "(Lnet/minecraft/core/Holder;II)V",
                    &[JValue::Object(&holder), JValue::Int(100), JValue::Int(0)],
                )
                .map_err(|_| crate::java_error(env))?;
            let effect = env
                .new_object(
                    "net/minecraft/world/item/consume_effects/ApplyStatusEffectsConsumeEffect",
                    "(Lnet/minecraft/world/effect/MobEffectInstance;F)V",
                    &[JValue::Object(&instance), JValue::Float(1.0)],
                )
                .map_err(|_| crate::java_error(env))?;
            let setter = env
                .call_method(
                    &consumers[0],
                    "onConsume",
                    format!(
                        "(Lnet/minecraft/world/item/consume_effects/ConsumeEffect;)L{builder_cls};"
                    ),
                    &[JValue::Object(&effect)],
                )
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            assert!(env.is_same_object(&setter, &consumers[0]).unwrap());
            let consumer = env
                .call_method(&setter, "build", format!("()L{consumer_cls};"), &[])
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            assert!(is_placeholder(env, &consumer));
            let result = env
                .call_method(
                    &item,
                    "food",
                    format!("(L{food_cls};L{consumer_cls};)L{item_cls};"),
                    &[JValue::Object(&products[1]), JValue::Object(&consumer)],
                )
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            assert!(env.is_same_object(&item, &result).unwrap());
            // Farmer's Delight: a timed drink, stored as the item's component.
            let drink = env
                .call_static_method(
                    factory_cls,
                    "defaultDrink",
                    format!("()L{builder_cls};"),
                    &[],
                )
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            assert!(!is_placeholder(env, &drink));
            let counted = with(|s| s.unknown_count());
            let setter = env
                .call_method(
                    &drink,
                    "consumeSeconds",
                    format!("(F)L{builder_cls};"),
                    &[JValue::Float(0.8)],
                )
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            assert!(env.is_same_object(&drink, &setter).unwrap());
            assert_eq!(with(|s| s.unknown_count()), counted);
            let timed = env
                .call_method(&setter, "build", format!("()L{consumer_cls};"), &[])
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            assert!(is_placeholder(env, &timed));
            assert_eq!(with(|s| s.unknown_count()), counted + 1);
            let component_type = env
                .call_static_method(
                    "net/minecraft/core/component/DataComponents",
                    "$decaf$get$CONSUMABLE",
                    "()Lnet/minecraft/core/component/DataComponentType;",
                    &[],
                )
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            let default_food = env
                .call_static_method(
                    factory_cls,
                    "$decaf$get$DEFAULT_FOOD",
                    format!("()L{consumer_cls};"),
                    &[],
                )
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            assert!(is_placeholder(env, &default_food));
            // Farmer's Delight ModItems.foodItem and drinkItem: `value != null ? value : DEFAULT`.
            // Only the captured build has an answer, and only to a null check.
            let before = with(|s| s.unknown_count());
            let build = "Consumable$Builder#build";
            for (value, site, refused) in [
                (&timed, "ifnull", None),
                (&timed, "ifnonnull", None),
                (&consumer, "ifnull", None),
                (&timed, "instanceof java/lang/Record", Some(build)),
                (&timed, "monitorenter", Some(build)),
                (&default_food, "ifnull", Some("Consumables#DEFAULT_FOOD")),
                (&edible, "ifnull", Some("FoodProperties$Builder#build")),
            ] {
                let text = env.new_string(site).unwrap();
                let answer = env
                    .call_static_method(
                        "decaf/rt/Placeholders",
                        "checked",
                        "(Ljava/lang/Object;Ljava/lang/String;)Ljava/lang/Object;",
                        &[JValue::Object(value), JValue::Object(&text)],
                    )
                    .and_then(|v| v.l());
                match (answer, refused) {
                    (Ok(answer), None) => assert!(env.is_same_object(&answer, value).unwrap()),
                    (Err(_), Some(producer)) => {
                        let error = crate::java_error(env);
                        assert!(error.contains(producer), "{site}: {error}");
                    }
                    (answer, _) => panic!("{site}: answered {}", answer.is_ok()),
                }
            }
            assert_eq!(with(|s| s.unknown_count()), before);
            for value in [&timed, &default_food] {
                let result = env
                    .call_method(
                        &item,
                        "component",
                        format!("(Lnet/minecraft/core/component/DataComponentType;Ljava/lang/Object;)L{item_cls};"),
                        &[JValue::Object(&component_type), JValue::Object(value)],
                    )
                    .and_then(|v| v.l())
                    .map_err(|_| crate::java_error(env))?;
                assert!(env.is_same_object(&item, &result).unwrap());
            }
            let before = with(|s| s.unknown_count());
            assert!(
                env.call_method(&products[0], "nutrition", "()I", &[])
                    .is_err()
            );
            let error = crate::java_error(env);
            assert!(error.contains("FoodProperties$Builder#build"), "{error}");
            assert!(
                env.call_method(&consumer, "consumeSeconds", "()F", &[])
                    .is_err()
            );
            let error = crate::java_error(env);
            assert!(error.contains("Consumable$Builder#build"), "{error}");
            assert_eq!(with(|s| s.unknown_count()), before);
            Ok(())
        })
        .unwrap();
        attachment.detach().unwrap();
        // SAFETY: the session has ended and its owner detached.
        unsafe { vm.destroy() }.unwrap();
        std::fs::remove_dir_all(out).unwrap();
    }

    #[test]
    fn feature_flag_set_needs_the_verified_fabric_table() {
        let mut facts = Facts::default();
        facts.insert_class(super::super::FEATURE_FLAG_SET, Shim::default());
        facts.set_full_surface_digest(
            "c7d02f8d9c00c8cf17c54e7efd5bc67dc18f331bb140c76a0ae6fe20b8ec44cd",
        );
        let mut state = State::new(StdHost::with_counted_history(), facts);
        for key in ["vanilla:1", "empty:0"] {
            let handle = HostRef::new(HostKind::FeatureFlagSet, key);
            assert!(state.exact_shim_class(&handle).is_none());
        }
    }

    /// Exercise the generated field getters and the actual Object methods on the
    /// pinned class. Strong pins belong to this session, even across two starts.
    #[test]
    #[ignore = "requires pinned Fabric DECAF_MODMETA_SHIMS and DECAF_SCAN_LIBS_CP"]
    fn feature_flag_set_static_identity() {
        let dir = PathBuf::from(std::env::var_os("DECAF_MODMETA_SHIMS").unwrap());
        let Some((vm, out)) =
            bridge_fixture_with_shims("feature_flag_set_static_identity", Some(&dir))
        else {
            return;
        };
        let mut attachment = vm.attach().unwrap();
        // SAFETY: all JNI references stay within this attachment.
        let mut env = unsafe { attachment.raw_env() };
        crate::sandbox::register(&mut env).unwrap();
        let mut previous = Vec::new();
        for _ in 0..2 {
            super::super::scope(&mut env, |env| {
                let facts = Facts::read(dir.join("facts.txt").to_str().unwrap())?;
                let _session = install(State::try_new(StdHost::with_counted_history(), facts)?);
                let flags = "net/minecraft/world/flag/FeatureFlags";
                let set = "net/minecraft/world/flag/FeatureFlagSet";
                let desc = "Lnet/minecraft/world/flag/FeatureFlagSet;";
                // The mask alone never identifies a static. This includes fresh
                // sets with the same vanilla bit as VANILLA_SET.
                for key in ["n:1:1", "n:2:0", "vanilla:2", "empty:1"] {
                    let handle = HostRef::new(HostKind::FeatureFlagSet, key);
                    assert!(with(|s| s.exact_shim_class(&handle).is_none()));
                    assert!(!with(|s| s.should_session_pin(&Value::Host(handle))));
                }
                let mut get = |class, name| {
                    env.call_static_method(class, name, format!("(){desc}"), &[])
                        .and_then(|v| v.l())
                        .map_err(|_| crate::java_error(env))
                };
                let vanilla = get(flags, "$decaf$get$VANILLA_SET")?;
                let other = get(flags, "$decaf$get$DEFAULT_FLAGS")?;
                let empty = get(set, "of")?;
                let again = get(set, "of")?;
                assert!(env.is_same_object(&vanilla, &other).unwrap());
                assert!(env.is_same_object(&empty, &again).unwrap());
                assert!(!env.is_same_object(&vanilla, &empty).unwrap());
                let mut held = Vec::new();
                // 26.3 uses (int) HashCommon.mix(mask), masks 1 and 0.
                for (object, is_empty, hash) in [(&vanilla, false, -1731926831), (&empty, true, 0)]
                {
                    assert!(env.is_instance_of(object, set).unwrap());
                    assert_eq!(
                        env.call_method(object, "isEmpty", "()Z", &[])
                            .and_then(|v| v.z())
                            .map_err(|_| crate::java_error(env))?,
                        is_empty
                    );
                    assert_eq!(
                        env.call_method(object, "hashCode", "()I", &[])
                            .and_then(|v| v.i())
                            .map_err(|_| crate::java_error(env))?,
                        hash
                    );
                    assert_eq!(
                        env.call_method(
                            object,
                            "equals",
                            "(Ljava/lang/Object;)Z",
                            &[JValue::Object(&vanilla)]
                        )
                        .and_then(|v| v.z())
                        .map_err(|_| crate::java_error(env))?,
                        !is_empty
                    );
                    let text = env
                        .call_method(object, "toString", "()Ljava/lang/String;", &[])
                        .and_then(|v| v.l())
                        .map_err(|_| crate::java_error(env))?;
                    let text: String = env.get_string((&text).into()).unwrap().into();
                    assert_eq!(
                        text,
                        format!("net.minecraft.world.flag.FeatureFlagSet@{hash:x}")
                    );
                    with(|s| {
                        let value = s.decode_value(env, object, desc).ok().unwrap();
                        let id = s.handles.id(&value).unwrap();
                        assert!(s.session_pins.contains_key(&id));
                    });
                    for old in &previous {
                        assert!(!env.is_same_object(object, old).unwrap());
                    }
                    held.push(env.new_global_ref(object).unwrap());
                }
                previous = held;
                assert_eq!(with(|s| s.backend.host().unknown_host_call_count()), 0);
                Ok(())
            })
            .unwrap();
        }
        drop(previous);
        attachment.detach().unwrap();
        // SAFETY: both sessions have closed and the owner detached.
        unsafe { vm.destroy() }.unwrap();
        std::fs::remove_dir_all(out).unwrap();
    }

    // Use the generated getters themselves, including the shim's route IDs and checkcasts.
    #[test]
    #[ignore = "requires pinned Fabric DECAF_MODMETA_SHIMS and DECAF_SCAN_LIBS_CP"]
    fn command_permission_constants_cross_as_session_objects() {
        let dir = PathBuf::from(std::env::var_os("DECAF_MODMETA_SHIMS").unwrap());
        let Some((vm, out)) = bridge_fixture_with_shims(
            "command_permission_constants_cross_as_session_objects",
            Some(&dir),
        ) else {
            return;
        };
        let mut attachment = vm.attach().unwrap();
        // SAFETY: all JNI references stay within this attachment.
        let mut env = unsafe { attachment.raw_env() };
        crate::sandbox::register(&mut env).unwrap();
        let mut previous = Vec::new();
        for _ in 0..2 {
            super::super::scope(&mut env, |env| {
                let facts = Facts::read(dir.join("facts.txt").to_str().unwrap())?;
                let _session = install(State::try_new(StdHost::with_counted_history(), facts)?);
                let commands = "net/minecraft/commands/Commands";
                let permissions = "net/minecraft/server/permissions/Permissions";
                let permission = "Lnet/minecraft/server/permissions/Permission;";
                let check = "Lnet/minecraft/server/permissions/PermissionCheck;";
                let mut held = Vec::new();
                let mut failures = Vec::new();
                for (owner, name, desc) in [
                    (permissions, "COMMANDS_OWNER", permission),
                    (commands, "LEVEL_OWNERS", check),
                    (commands, "LEVEL_GAMEMASTERS", check),
                    (commands, "LEVEL_ADMINS", check),
                    (permissions, "COMMANDS_GAMEMASTER", permission),
                ] {
                    let get = format!("$decaf$get${name}");
                    let sig = format!("(){desc}");
                    let first = env
                        .call_static_method(owner, &get, &sig, &[])
                        .and_then(|v| v.l())
                        .map_err(|_| crate::java_error(env))?;
                    assert!(!first.is_null());
                    let again = match env
                        .call_static_method(owner, &get, &sig, &[])
                        .and_then(|v| v.l())
                    {
                        Ok(obj) => obj,
                        Err(_) => {
                            failures.push(format!("{name}: {}", crate::java_error(env)));
                            continue;
                        }
                    };
                    assert!(env.is_same_object(&first, &again).unwrap());
                    assert!(
                        env.call_method(
                            &first,
                            "equals",
                            "(Ljava/lang/Object;)Z",
                            &[JValue::Object(&again)]
                        )
                        .and_then(|v| v.z())
                        .map_err(|_| crate::java_error(env))?
                    );
                    with(|s| {
                        let value = s.decode_value(env, &first, desc).ok().unwrap();
                        let id = s.handles.id(&value).unwrap();
                        assert!(s.session_pins.contains_key(&id), "unpinned {name}");
                    });
                    held.push(env.new_global_ref(first).unwrap());
                }
                assert!(failures.is_empty(), "{failures:?}");
                for (i, object) in held.iter().enumerate() {
                    for other in previous.iter().chain(&held[..i]) {
                        assert!(!env.is_same_object(object, other).unwrap());
                    }
                }
                previous = held;
                assert_eq!(with(|s| s.backend.host().unknown_host_call_count()), 0);
                // Another permission at level 2 while COMMANDS_GAMEMASTER lives. An equal
                // level does not prove object identity.
                let sig = format!("(){permission}");
                assert!(
                    env.call_static_method(
                        permissions,
                        "$decaf$get$COMMANDS_ENTITY_SELECTORS",
                        &sig,
                        &[]
                    )
                    .is_err()
                );
                let error = crate::java_error(env);
                assert!(error.contains("unresolved host identity"), "{error}");
                Ok(())
            })
            .unwrap();
        }
        drop(previous);
        attachment.detach().unwrap();
        // SAFETY: the last scope joined its reaper and the owner detached.
        unsafe { vm.destroy() }.unwrap();
        std::fs::remove_dir_all(out).unwrap();
    }

    #[test]
    fn sequential_scopes_reopen_handles() {
        let Some((vm, out)) = bridge_fixture("sequential_scopes_reopen_handles") else {
            return;
        };
        // Only this test runs in the child. Bound even a stuck JNI call or shutdown.
        thread::spawn(|| {
            thread::sleep(Duration::from_secs(60));
            eprintln!("sequential bridge scopes timed out");
            std::process::exit(1);
        });
        let mut attachment = vm.attach().unwrap();
        // SAFETY: all JNI references stay within this attachment.
        let mut env = unsafe { attachment.raw_env() };
        crate::sandbox::register(&mut env).unwrap();
        let mut seen = std::collections::HashSet::new();
        for scope in 1..=3 {
            super::super::scope(&mut env, |env| {
                for _ in 0..2 {
                    let session = install(State::try_new(
                        StdHost::with_counted_history(),
                        Facts::default(),
                    )?);
                    let root = env
                        .call_static_method(PROBE, "linkScopeRoot", "()J", &[])
                        .and_then(|v| v.j())
                        .map_err(|_| crate::java_error(env))?;
                    assert!(seen.insert(root), "reused retired handle {root}");
                    assert!(with(|s| s.handles.get(root).is_some()));

                    let object = env.new_object("java/lang/Object", "()V", &[]).unwrap();
                    let ephemeral = env
                        .call_static_method(
                            "decaf/rt/Bridge",
                            "linkHandle",
                            "(Ljava/lang/Object;)J",
                            &[JValue::Object(&object)],
                        )
                        .and_then(|v| v.j())
                        .map_err(|_| crate::java_error(env))?;
                    assert!(seen.insert(ephemeral));
                    assert!(with(|s| s.handles.get(ephemeral).is_some()));
                    env.delete_local_ref(object).unwrap();
                    assert!(
                        env.call_static_method(PROBE, "awaitEntries", "(I)Z", &[JValue::Int(1)])
                            .and_then(|v| v.z())
                            .map_err(|_| crate::java_error(env))?
                    );
                    // Java removes the weak key just before entering the release native.
                    let deadline = Instant::now() + Duration::from_secs(5);
                    while with(|s| s.handles.get(ephemeral).is_some()) {
                        assert!(
                            Instant::now() < deadline,
                            "native handle was never released"
                        );
                        thread::sleep(Duration::from_millis(10));
                    }
                    assert!(with(|s| s.handles.get(root).is_some()));
                    drop(session);
                    env.call_static_method(
                        PROBE,
                        "checkRetiredHandles",
                        "(Z)V",
                        &[JValue::Bool(0)],
                    )
                    .map_err(|_| crate::java_error(env))?;
                }
                Ok(())
            })
            .unwrap_or_else(|e| panic!("scope {scope}: {e}"));
            assert!(super::super::is_quiesced());
            env.call_static_method(PROBE, "checkRetiredHandles", "(Z)V", &[JValue::Bool(1)])
                .unwrap_or_else(|_| panic!("{}", crate::java_error(&mut env)));
        }
        attachment.detach().unwrap();
        // SAFETY: the last scope joined its reaper and the owner detached.
        unsafe { vm.destroy() }.unwrap();
        std::fs::remove_dir_all(out).unwrap();
    }

    #[test]
    #[ignore = "requires pinned Fabric DECAF_MODMETA_SHIMS and DECAF_SCAN_LIBS_CP"]
    fn json_converter_boxed_origin() {
        let dir = PathBuf::from(std::env::var_os("DECAF_MODMETA_SHIMS").unwrap());
        let Some((vm, out)) = bridge_fixture_with_shims("json_converter_boxed_origin", Some(&dir))
        else {
            return;
        };
        let mut attachment = vm.attach().unwrap();
        // SAFETY: all JNI references stay within this attachment.
        let mut env = unsafe { attachment.raw_env() };
        crate::sandbox::register(&mut env).unwrap();
        let mut previous = None;
        for _ in 0..2 {
            super::super::scope(&mut env, |env| {
                let facts = Facts::read(dir.join("facts.txt").to_str().unwrap())?;
                let owner = super::super::FILE_TO_ID;
                assert!(audited_object_classes(&facts).contains(&owner));
                let _session = install(State::try_new(StdHost::with_counted_history(), facts)?);
                let desc = "(Ljava/lang/String;)Lnet/minecraft/resources/FileToIdConverter;";
                let ty = "Lnet/minecraft/resources/FileToIdConverter;";
                let id = with(|s| s.routes.declared(owner, "json", desc).unwrap());
                let arg = env.new_string("textures").unwrap();
                let one = env.new_object_array(1, "java/lang/Object", &arg).unwrap();
                let record = env
                    .call_static_method(
                        "decaf/rt/Bridge",
                        "call",
                        "(ILjava/lang/Object;[Ljava/lang/Object;)Ljava/lang/Object;",
                        &[
                            JValue::Int(id),
                            JValue::Object(&JObject::null()),
                            JValue::Object(&one),
                        ],
                    )
                    .and_then(|v| v.l())
                    .map_err(|_| crate::java_error(env))?;
                let prefix = env
                    .call_method(&record, "prefix", "()Ljava/lang/String;", &[])
                    .and_then(|v| v.l())
                    .map_err(|_| crate::java_error(env))?;
                assert!(env.is_same_object(&arg, &prefix).unwrap());
                let mut fields = Vec::new();
                for name in ["prefix", "extension"] {
                    let stored = env
                        .get_field(&record, name, "Ljava/lang/String;")
                        .and_then(|v| v.l())
                        .map_err(|_| crate::java_error(env))?;
                    let via_field = env
                        .call_static_method(
                            owner,
                            format!("$decaf$get${name}"),
                            format!("({ty})Ljava/lang/String;"),
                            &[JValue::Object(&record)],
                        )
                        .and_then(|v| v.l())
                        .map_err(|_| crate::java_error(env))?;
                    let read = env
                        .call_method(&record, name, "()Ljava/lang/String;", &[])
                        .and_then(|v| v.l())
                        .map_err(|_| crate::java_error(env))?;
                    assert!(env.is_same_object(&stored, &read).unwrap());
                    assert!(env.is_same_object(&stored, &via_field).unwrap());
                    fields.push(stored);
                }
                assert!(env.is_same_object(&fields[0], &arg).unwrap());
                let value = super::super::linked_value(env, &record)?.unwrap();
                let Value::Host(h) = &value else {
                    panic!("missing converter handle")
                };
                assert_eq!(h.kind(), HostKind::FileToIdConverter);
                let alias = super::super::java_for_or_why(env, value.clone(), ty)?;
                assert!(env.is_same_object(&record, &alias).unwrap());
                let copy = Value::Host(HostRef::new(h.kind(), h.key()));
                for descriptor in [ty, "Ljava/lang/Object;"] {
                    assert!(super::super::java_for_or_why(env, copy.clone(), descriptor).is_err());
                    let erased = super::super::java_for_or_why(env, value.clone(), descriptor)?;
                    assert!(env.is_same_object(&record, &erased).unwrap());
                }
                with(|s| {
                    assert_eq!(s.unknown_count() + s.refusals.len(), 0);
                    assert!(!s.session_pins.contains_key(&s.handles.id(&value).unwrap()));
                });
                let bad = env
                    .new_object_array(1, "java/lang/Object", &record)
                    .unwrap();
                let extra = env.new_object_array(2, "java/lang/Object", &arg).unwrap();
                let null = JObject::null();
                for (receiver, operands) in [(&record, &one), (&null, &bad), (&null, &extra)] {
                    let before = with(|s| s.unknown_count() + s.refusals.len());
                    assert!(
                        env.call_static_method(
                            "decaf/rt/Bridge",
                            "call",
                            "(ILjava/lang/Object;[Ljava/lang/Object;)Ljava/lang/Object;",
                            &[
                                JValue::Int(id),
                                JValue::Object(receiver),
                                JValue::Object(operands)
                            ]
                        )
                        .is_err()
                    );
                    let why = crate::java_error(env);
                    assert!(why.contains("decaf.rt.Refused"), "{why}");
                    assert_eq!(with(|s| s.unknown_count() + s.refusals.len()), before + 1);
                }
                // The constructor keeps both of its arguments, whatever the extension.
                let ctor = "(Ljava/lang/String;Ljava/lang/String;)V";
                let init = with(|s| s.routes.declared(owner, "<init>", ctor).unwrap());
                let suffix = env.new_string(".png").unwrap();
                let operands = [JValue::Object(&arg), JValue::Object(&suffix)];
                let made = env
                    .new_object(owner, ctor, &operands)
                    .map_err(|_| crate::java_error(env))?;
                let keeps_arguments = |env: &mut JNIEnv| {
                    for (name, given) in [("prefix", &arg), ("extension", &suffix)] {
                        let stored = env
                            .get_field(&made, name, "Ljava/lang/String;")
                            .and_then(|v| v.l())
                            .unwrap();
                        assert!(env.is_same_object(&stored, given).unwrap());
                    }
                };
                keeps_arguments(env);
                let linked = super::super::linked_value(env, &made)?.unwrap();
                assert!(matches!(&linked, Value::Host(h)
                    if h.file_converter_parts() == Some(("textures", ".png"))));
                let alias_of_made = super::super::java_for_or_why(env, linked, ty)?;
                assert!(env.is_same_object(&made, &alias_of_made).unwrap());
                // Neither kind of live record can be constructed again.
                for receiver in [&made, &record] {
                    let before = with(|s| s.unknown_count() + s.refusals.len());
                    assert!(
                        env.call_static_method(
                            "decaf/rt/Bridge",
                            "call",
                            "(ILjava/lang/Object;[Ljava/lang/Object;)Ljava/lang/Object;",
                            &[
                                JValue::Int(init),
                                JValue::Object(receiver),
                                JValue::Object(&extra)
                            ]
                        )
                        .is_err()
                    );
                    let why = crate::java_error(env);
                    assert!(why.contains("decaf.rt.Refused"), "{why}");
                    assert_eq!(with(|s| s.unknown_count() + s.refusals.len()), before + 1);
                }
                keeps_arguments(env);
                // Until the launch's Mixins are known, one may have code in the constructor.
                use horizon_native_java::GameMixins;
                with(|s| s.backend.host().install_game_mixins(GameMixins::Pending));
                assert!(env.new_object(owner, ctor, &operands).is_err());
                let why = crate::java_error(env);
                assert!(why.contains("decaf.rt.Refused"), "{why}");
                with(|s| s.backend.host().install_game_mixins(GameMixins::Absent));
                if let Some((old, old_value)) = previous.take() {
                    assert!(super::super::java_for_or_why(env, old_value, ty).is_err());
                    assert!(
                        env.call_method(&old, "prefix", "()Ljava/lang/String;", &[])
                            .is_err()
                    );
                    assert!(crate::java_error(env).contains("stale cross-session"));
                }
                previous = Some((alias, value));
                Ok(())
            })
            .unwrap();
        }
        drop(previous);
        attachment.detach().unwrap();
        // SAFETY: the last scope joined its reaper and the owner detached.
        unsafe { vm.destroy() }.unwrap();
        std::fs::remove_dir_all(out).unwrap();
    }

    #[test]
    fn typed_calls_and_vm_shutdown_on_attached_threads() {
        let Some((vm, out)) = bridge_fixture("typed_calls_and_vm_shutdown_on_attached_threads")
        else {
            return;
        };
        let vm_ref = &vm;
        let mut attachment = vm.attach().unwrap();
        // SAFETY: the scope and test release every reference before detaching.
        let mut env = unsafe { attachment.raw_env() };
        let call = |env: &mut JNIEnv, method, signature, args: &[JValue]| {
            if env
                .call_static_method(PROBE, method, signature, args)
                .is_err()
            {
                panic!("{}", crate::java_error(env));
            }
        };
        // Regression check for Bridge.isShimLinked: calling tryIsShim before register_on must
        // return -1 without throwing and must NOT latch isShimLinked to false permanently once
        // register_on binds natives inside scope().
        {
            let d = env
                .new_string("0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef")
                .unwrap();
            let n = env.new_string("net/minecraft/core/Vec3i").unwrap();
            let pre_reg = env
                .call_static_method(
                    "decaf/rt/Bridge",
                    "tryIsShim",
                    "(Ljava/lang/String;Ljava/lang/String;)I",
                    &[JValue::Object(&d), JValue::Object(&n)],
                )
                .and_then(|v| v.i())
                .unwrap_or_else(|_| panic!("{}", crate::java_error(&mut env)));
            assert_eq!(pre_reg, -1, "tryIsShim before register_on must return -1");
            assert!(!env.exception_check().unwrap());
        }
        let result = thread::scope(|threads| {
            super::super::scope(&mut env, |env| {
                // `Refused` logs itself through the sandbox's natives.
                crate::sandbox::register(env)?;
                let (_session, ids) = setup(env)?;
                let ids = env.new_global_ref(ids).unwrap();
                // The call runs once. Only encoding its answer is retried while the
                // carrier's initializer runs, so the model's side effect happens once.
                let before = with(|s| s.backend.host_calls);
                let component = env
                    .call_static_method(PROBE, "componentOnce", "()Ljava/lang/Object;", &[])
                    .map_err(|_| crate::java_error(env))?
                    .l()
                    .map_err(|e| e.to_string())?;
                assert!(
                    env.is_instance_of(&component, "net/minecraft/network/chat/MutableComponent")
                        .unwrap()
                );
                env.delete_local_ref(component).unwrap();
                with(|s| {
                    assert_eq!(
                        s.backend.host_calls,
                        before + 1,
                        "a call whose answer needed a class initializer ran twice"
                    )
                });
                let barrier = Barrier::new(4);
                thread::scope(|scope| {
                    for _ in 0..4 {
                        scope.spawn(|| {
                            super::super::with_thread(|| {
                                let mut worker = vm.attach().unwrap();
                                // SAFETY: this worker retains no references past its attachment.
                                let mut env = unsafe { worker.raw_env() };
                                barrier.wait();
                                call(
                                    &mut env,
                                    "answers",
                                    "([JI)V",
                                    &[JValue::Object(ids.as_obj()), JValue::Int(2000)],
                                );
                                worker.detach().unwrap();
                            })
                        });
                    }
                });
                with(|s| {
                    // Four answers on each of four workers, 2,000 times, and the
                    // component call that ran once.
                    assert_eq!(s.backend.host_calls, 32_001);
                    assert_eq!(s.backend.host().unknown_host_call_count(), 0);
                    assert_eq!(s.backend.host().posted_event_count(), 8_000);
                });
                with(|s| s.backend.host_only = true);
                call(env, "counted", "()V", &[]);
                with(|s| {
                    assert_eq!(s.backend.host().unknown_host_call_count(), 2);
                    assert!(
                        s.refusals.is_empty(),
                        "counted references are already counted in StdHost"
                    );
                });
                let old_id = env
                    .call_static_method(PROBE, "awaitCollection", "()J", &[])
                    .and_then(|v| v.j())
                    .unwrap_or_else(|_| panic!("{}", crate::java_error(env)));
                let start = Instant::now();
                while with(|s| s.handles.get(old_id).is_some()) {
                    assert!(
                        start.elapsed() < Duration::from_secs(5),
                        "cleaner retained the Rust value"
                    );
                    thread::sleep(Duration::from_millis(10));
                }
                call(env, "reuse", "(J)V", &[JValue::Long(old_id)]);
                call(env, "cachedStrings", "()V", &[]);
                with(|s| {
                    assert_eq!(s.backend.host().unknown_host_call_count(), 2);
                    assert_eq!(s.refusals.len(), 2);
                    assert_eq!(s.stored_string_receivers(), 0);
                });
                // A stored field's String is one Java object per receiver, and leaves with
                // the receiver's handle. The reads count nothing.
                let receiver = env
                    .call_static_method(PROBE, "storedStrings", "()J", &[])
                    .and_then(|v| v.j())
                    .unwrap_or_else(|_| panic!("{}", crate::java_error(env)));
                let start = Instant::now();
                while with(|s| {
                    s.handles.get(receiver).is_some() || s.stored_string_receivers() != 0
                }) {
                    assert!(
                        start.elapsed() < Duration::from_secs(5),
                        "a released receiver kept its stored Strings"
                    );
                    thread::sleep(Duration::from_millis(10));
                }
                with(|s| {
                    assert_eq!(s.backend.host().unknown_host_call_count(), 2);
                    assert_eq!(s.refusals.len(), 2);
                });
                // Each use of the placeholder `counted` stored is refused, naming the counted
                // call, whether Java or a native sees the use. Storing, capturing and handing
                // it back answer. Nothing is counted or logged again.
                let uses = env
                    .call_static_method(PROBE, "placeholderUses", "()[Ljava/lang/String;", &[])
                    .and_then(|v| v.l())
                    .unwrap_or_else(|_| panic!("{}", crate::java_error(env)));
                let uses = JObjectArray::from(uses);
                let n = env.get_array_length(&uses).unwrap();
                let used = "unknown value from counted host call net/minecraft/server/level/ServerLevel#missingReference()Ljava/util/List; was used";
                let mut messages = Vec::new();
                for index in 0..n {
                    let text = env.get_object_array_element(&uses, index).unwrap();
                    let text: String = env.get_string(&JString::from(text)).unwrap().into();
                    messages.push(text);
                }
                let sites: Vec<_> = messages
                    .iter()
                    .map(|m| m.strip_suffix(used).unwrap_or_else(|| panic!("{m}")))
                    .collect();
                assert_eq!(
                    sites,
                    [
                        "java/lang/Object#toString()Ljava/lang/String;: ",
                        "java/lang/Object#hashCode()I: ",
                        "java/lang/Object#equals(Ljava/lang/Object;)Z: ",
                        "java/util/List#size()I: ",
                        "java/lang/Object#toString()Ljava/lang/String;: ",
                        "java/lang/Object#hashCode()I: ",
                        "java/lang/Object#equals(Ljava/lang/Object;)Z: ",
                        "java/lang/Object#toString()Ljava/lang/String;: ",
                        // The native's refusal names the route it was given the receiver for.
                        "java/util/List#size()I: ",
                    ]
                );
                with(|s| {
                    assert_eq!(s.backend.host().unknown_host_call_count(), 2);
                    assert_eq!(s.refusals.len(), 2);
                });
                value_objects(env);
                call(env, "checkInherited", "()V", &[]);
                call(env, "checkFastPaths", "()V", &[]);
                with(|s| {
                    // The static inherited call was counted once, under its symbolic
                    // owner rather than the declaration's.
                    assert!(
                        s.unknown_calls()
                            .contains(&("net/minecraft/core/BlockPos#staticX()I".into(), 1))
                    );
                    assert!(
                        !s.unknown_calls()
                            .iter()
                            .any(|(site, _)| site.starts_with("net/minecraft/core/Vec3i#"))
                    );
                });
                call(env, "registerListener", "()V", &[]);
                with(|s| {
                    assert_eq!(s.model_pin_count(), 1, "the listener was not pinned");
                });
                let listener = env
                    .call_static_method(PROBE, "registeredListener", "()J", &[])
                    .unwrap()
                    .j()
                    .unwrap();
                // The pin is the registered object, and pinning it again changes nothing.
                let same = with(|s| {
                    let pinned = s.pinned_object(listener)?;
                    let object = super::super::object_for_id(env, listener).ok()?;
                    let same = env.is_same_object(pinned.as_obj(), &object).ok()?;
                    env.delete_local_ref(object).ok()?;
                    Some(same)
                })
                .ok_or_else(|| "no pin for the registered listener".to_owned())?;
                assert!(same, "the pin is not the registered object");
                with(|s| {
                    s.retain_for_model(env, listener).unwrap();
                    assert_eq!(s.model_pin_count(), 1);
                    assert!(s.release_for_model(listener));
                    assert!(!s.release_for_model(listener));
                });
                // Released by hand, the object lives on as an ordinary handle.
                call(
                    env,
                    "listenerStillAnswers",
                    "(J)V",
                    &[JValue::Long(listener)],
                );
                call(env, "registerListener", "()V", &[]);
                with(|s| assert_eq!(s.model_pin_count(), 1));
                // The second registration made a new object, with a new handle.
                let again = env
                    .call_static_method(PROBE, "registeredListener", "()J", &[])
                    .unwrap()
                    .j()
                    .unwrap();
                assert_ne!(again, listener);
                call(env, "unregisterListener", "(J)V", &[JValue::Long(again)]);
                with(|s| {
                    assert_eq!(s.model_pin_count(), 0, "unregister did not release");
                    assert!(s.pinned_object(again).is_none());
                });
                call(
                    env,
                    "checkLinkedRoutes",
                    "([J)V",
                    &[JValue::Object(ids.as_obj())],
                );
                with(|s| {
                    assert!(
                        s.unknown_calls()
                            .contains(&("probe/ExternalChild#<init>()V".into(), 1))
                    );
                    // The two `counted` reads, the initializer's read, the static inherited
                    // call, the two registrations and the constructor. The bus answers
                    // `unregister`, so it counts nothing.
                    assert_eq!(s.unknown_count(), 7, "{:?}", s.unknown_calls());
                });
                // A protected method inherited from a superclass takes the alias route
                // too: it is counted under the owner the mod named, and once under its
                // declaration for the direct call. The override counts nothing.
                call(env, "checkProtectedInherited", "()V", &[]);
                with(|s| {
                    let counts = s.unknown_calls();
                    assert_eq!(
                        counts
                            .iter()
                            .filter(|(site, _)| site.starts_with("decaf/rt/ProtectedStub"))
                            .map(|(site, count)| (site.as_str(), *count))
                            .collect::<Vec<_>>(),
                        [
                            ("decaf/rt/ProtectedStub#getX()I", 1),
                            ("decaf/rt/ProtectedStub$Middle#getX()I", 1),
                        ],
                        "{counts:?}"
                    );
                    // The cross-package call is counted under the mod class it named.
                    assert!(
                        counts.contains(&("probe/mod/CrossPackage#getX()I".into(), 1)),
                        "{counts:?}"
                    );
                });
                // NeoForge's attachment builder keeps one handler of each kind. A call
                // that stores another handler releases the one it kept before.
                let fresh = |env: &mut JNIEnv| -> i64 {
                    env.call_static_method(PROBE, "freshObject", "()J", &[])
                        .and_then(|value| value.j())
                        .unwrap_or_else(|_| panic!("{}", crate::java_error(env)))
                };
                let handler_route = with(|s| Arc::clone(s.route(COPY_HANDLER).unwrap()));
                let (builder, first, second) = (fresh(env), fresh(env), fresh(env));
                let store = |env: &mut JNIEnv, handler: i64| {
                    with(|s| {
                        s.keep_model_arguments(
                            env,
                            &handler_route,
                            builder,
                            &[handler],
                            &Value::Void,
                        )
                    })
                    .unwrap();
                };
                store(env, first);
                assert_eq!(with(|s| s.model_pin_count()), 1);
                store(env, first);
                assert_eq!(
                    with(|s| s.model_pin_count()),
                    1,
                    "storing the same handler again pinned it twice"
                );
                store(env, second);
                with(|s| {
                    assert!(
                        s.pinned_object(first).is_none(),
                        "the replaced handler is still pinned"
                    );
                    assert!(
                        s.pinned_object(second).is_some(),
                        "the new handler is not pinned"
                    );
                    assert_eq!(s.model_pin_count(), 1);
                });
                store(env, first);
                with(|s| {
                    assert!(s.pinned_object(second).is_none());
                    assert!(s.pinned_object(first).is_some());
                    assert_eq!(s.model_pin_count(), 1);
                });
                // Blocking #1: Bridge.isShim answers from Rust's facts table normally and returns
                // -1 cleanly (without deadlocking or unwinding) when called re-entrantly while
                // STATE is locked or THREAD_CONTEXT is InCall.
                {
                    let digest = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
                    fn call_is_shim(
                        env: &mut JNIEnv<'_>,
                        d: Option<&str>,
                        name: Option<&str>,
                    ) -> i32 {
                        let d_obj = match d {
                            Some(s) => jni::objects::JObject::from(env.new_string(s).unwrap()),
                            None => jni::objects::JObject::null(),
                        };
                        let n_obj = match name {
                            Some(s) => jni::objects::JObject::from(env.new_string(s).unwrap()),
                            None => jni::objects::JObject::null(),
                        };
                        let ans = env
                            .call_static_method(
                                "decaf/rt/Bridge",
                                "isShim",
                                "(Ljava/lang/String;Ljava/lang/String;)I",
                                &[JValue::Object(&d_obj), JValue::Object(&n_obj)],
                            )
                            .and_then(|v| v.i())
                            .unwrap_or_else(|_| panic!("{}", crate::java_error(env)));
                        assert!(!env.exception_check().unwrap());
                        ans
                    }
                    assert_eq!(
                        call_is_shim(env, Some(digest), Some("net/minecraft/core/Vec3i")),
                        1
                    );
                    // Also check tryIsShim specifically: must answer 1/0 after register_on even
                    // though tryIsShim was already called before register_on above.
                    {
                        let d_obj = env.new_string(digest).unwrap();
                        let shim_name = env.new_string("net/minecraft/core/Vec3i").unwrap();
                        let non_shim = env.new_string("not/A/Shim").unwrap();
                        let yes = env
                            .call_static_method(
                                "decaf/rt/Bridge",
                                "tryIsShim",
                                "(Ljava/lang/String;Ljava/lang/String;)I",
                                &[JValue::Object(&d_obj), JValue::Object(&shim_name)],
                            )
                            .and_then(|v| v.i())
                            .unwrap_or_else(|_| panic!("{}", crate::java_error(env)));
                        let no = env
                            .call_static_method(
                                "decaf/rt/Bridge",
                                "tryIsShim",
                                "(Ljava/lang/String;Ljava/lang/String;)I",
                                &[JValue::Object(&d_obj), JValue::Object(&non_shim)],
                            )
                            .and_then(|v| v.i())
                            .unwrap_or_else(|_| panic!("{}", crate::java_error(env)));
                        assert_eq!(
                            yes, 1,
                            "tryIsShim must not stay latched false after register_on"
                        );
                        assert_eq!(
                            no, 0,
                            "tryIsShim must answer 0 for non-shim after register_on"
                        );
                    }
                    assert_eq!(call_is_shim(env, Some(digest), Some("not/A/Shim")), 0);
                    assert_eq!(
                        call_is_shim(env, Some("wrong"), Some("net/minecraft/core/Vec3i")),
                        -1
                    );
                    assert_eq!(
                        call_is_shim(env, None, Some("net/minecraft/core/Vec3i")),
                        -1
                    );
                    assert_eq!(call_is_shim(env, Some(digest), None), -1);
                    // Re-entrancy case 1: JNI upcall while STATE.lock() is held on the same thread.
                    let reentrant_under_lock =
                        with(|_| call_is_shim(env, Some(digest), Some("net/minecraft/core/Vec3i")));
                    assert_eq!(
                        reentrant_under_lock, -1,
                        "Bridge.isShim must return -1 instead of deadlocking while STATE is held"
                    );
                    // Re-entrancy case 2: THREAD_CONTEXT is InCall even without holding STATE.
                    let prev_ctx =
                        super::super::THREAD_CONTEXT.replace(super::super::ThreadContext::InCall);
                    let reentrant_in_call =
                        call_is_shim(env, Some(digest), Some("net/minecraft/core/Vec3i"));
                    super::super::THREAD_CONTEXT.set(prev_ctx);
                    assert_eq!(
                        reentrant_in_call, -1,
                        "Bridge.isShim must return -1 while THREAD_CONTEXT is InCall"
                    );
                }

                // Plan #9: non-capturing ConstantCallSite fast path + capturing slow path + altMetafactory,
                // plus SITES GC-shrink after ModClassLoader unload and concurrent keyOf stress.
                call(env, "checkLambdaFastAndSlowPaths", "()V", &[]);
                let scratch_str = env.new_string(out.to_str().unwrap()).unwrap();
                call(
                    env,
                    "checkLambdaSiteGcAndConcurrency",
                    "(Ljava/lang/String;)V",
                    &[JValue::Object(&scratch_str)],
                );
                // Lambdas a mod crosses are given back when the JVM collects them:
                // neither side's table grows with the number crossed.
                let crossed = with(|s| s.lambdas_crossed());
                let entries = env
                    .call_static_method(PROBE, "identityEntries", "()I", &[])
                    .and_then(|value| value.i())
                    .unwrap_or_else(|_| panic!("{}", crate::java_error(env)));
                call(
                    env,
                    "crossLambdas",
                    "(II)V",
                    &[JValue::Int(20_000), JValue::Int(100)],
                );
                with(|s| {
                    assert_eq!(s.lambdas_crossed(), crossed + 20_000);
                    // The hundred the fixture holds are live; the rest may have
                    // been collected and released already.
                    assert!(
                        s.live_lambdas() >= 100,
                        "{} crossed lambdas are live",
                        s.live_lambdas()
                    );
                });
                call(env, "dropHeldLambdas", "()V", &[]);
                let released = env
                    .call_static_method(PROBE, "awaitEntries", "(I)Z", &[JValue::Int(entries)])
                    .and_then(|value| value.z())
                    .unwrap_or_else(|_| panic!("{}", crate::java_error(env)));
                assert!(
                    released,
                    "the reaper did not release the collected lambdas' handles"
                );
                let keys = env
                    .call_static_method(PROBE, "freshLambdaKeys", "()I", &[])
                    .and_then(|value| value.i())
                    .unwrap_or_else(|_| panic!("{}", crate::java_error(env)));
                with(|s| {
                    assert!(
                        s.live_lambdas() <= 64,
                        "{} of the collected lambdas are still live",
                        s.live_lambdas()
                    );
                    assert_eq!(s.lambdas_crossed(), crossed + 20_000);
                });
                assert!(
                    keys <= 64,
                    "{keys} keys of collected lambdas are still held"
                );
                // A sandbox native reached from a thread the bridge did not admit
                // is a counted refusal, not an uncounted failure, and it is counted
                // once: under the outside-context count, which the verdicts add to
                // the bridge's refusals, and not again as the `Refused` is built.
                let (outside, refusals) =
                    with(|s| (super::super::outside_context_refusals(), s.refusals.len()));
                let refused = env
                    .call_static_method(PROBE, "consoleOnForeignThread", "()Z", &[])
                    .and_then(|value| value.z())
                    .unwrap_or_else(|_| panic!("{}", crate::java_error(env)));
                assert!(
                    refused,
                    "the foreign thread's console write was not refused"
                );
                with(|s| {
                    assert_eq!(
                        super::super::outside_context_refusals(),
                        outside + 1,
                        "the foreign thread's native was not refused once"
                    );
                    assert_eq!(
                        s.refusals.len(),
                        refusals,
                        "the foreign thread's refusal was counted twice: {:?}",
                        &s.refusals[refusals..]
                    );
                });

                let addresses = ffi_addresses();
                let ffi_probe = env.new_long_array(addresses.len() as i32).unwrap();
                env.set_long_array_region(&ffi_probe, 0, &addresses)
                    .unwrap();
                env.register_native_methods(
                    PROBE,
                    &[super::super::native(
                        "panicInJni",
                        "()V",
                        panic_in_jni as *mut std::ffi::c_void,
                    )],
                )
                .unwrap();
                call(
                    env,
                    "checkPanicBoundary",
                    "(J[J)V",
                    &[
                        JValue::Long(panic_in_ffi as *const () as i64),
                        JValue::Object(&ffi_probe),
                    ],
                );
                call(
                    env,
                    "checkUnadmitted",
                    "([J)V",
                    &[JValue::Object(ids.as_obj())],
                );
                assert_eq!(thread::spawn(|| empty()).join().unwrap(), FFM_REFUSED);

                let root = env
                    .call_static_method(PROBE, "shutdownRoot", "()Ljava/lang/Object;", &[])
                    .and_then(|v| v.l())
                    .unwrap();
                // A model pin is a JNI global root: it survives a collection while
                // the bridge is open and goes when the bridge closes.
                let pin = with(|s| {
                    let value =
                        Value::Host(HostRef::new(HostKind::JarObject, "probe/ShutdownRoot#1"));
                    let id = s.adopt(env, &root, value)?;
                    s.retain_for_model(env, id)?;
                    s.lambda_crossed("shutdown fixture", id);
                    s.model_object("shutdown fixture").ok_or(Fail::Jni)
                })
                .unwrap();
                // A global ref and the local ref are different handles for one object.
                assert!(env.is_same_object(pin.as_obj(), &root).unwrap());
                drop(pin);
                env.delete_local_ref(root).unwrap();
                call(env, "checkShutdownRootAlive", "()V", &[]);
                threads.spawn(move || {
                    super::super::with_thread(|| {
                        let mut worker = vm_ref.attach().unwrap();
                        // SAFETY: the callback and its JNI argument end before detaching.
                        let mut env = unsafe { worker.raw_env() };
                        call(
                            &mut env,
                            "callUntilShutdown",
                            "([J)V",
                            &[JValue::Object(ids.as_obj())],
                        );
                        drop(ids);
                        worker.detach().unwrap();
                    })
                });
                call(env, "waitForShutdownCaller", "()V", &[]);
                Err::<(), _>("fixture early return".to_owned())
            })
        });
        assert_eq!(result.unwrap_err(), "fixture early return");
        assert!(super::super::is_quiesced());
        call(&mut env, "checkShutdown", "()V", &[]);
        assert!(super::super::outside_context_refusals() >= 2);
        attachment.detach().unwrap();
        // SAFETY: cleanup joined the reaper and the fixture joined its caller.
        // All JNI references and all Rust worker attachments have been released.
        unsafe { vm.destroy() }.unwrap();
        std::fs::remove_dir_all(out).unwrap();
    }

    #[test]
    fn b4_b5_nb2_carrier_safety_and_optional_full_shims_scan() {
        // Dedicated child JVM (one HotSpot VM per process).
        if std::env::var_os("DECAF_CARRIER_SCAN_CHILD").is_none() {
            let output = Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "bridge::bench::tests::b4_b5_nb2_carrier_safety_and_optional_full_shims_scan",
                    "--nocapture",
                ])
                .env("DECAF_CARRIER_SCAN_CHILD", "1")
                .output()
                .unwrap();
            let stdout = String::from_utf8_lossy(&output.stdout);
            assert!(
                output.status.success() && stdout.contains("1 passed"),
                "{stdout}\n{}",
                String::from_utf8_lossy(&output.stderr)
            );
            if std::env::var_os("DECAF_SCAN_SHIMS_JAR").is_some() {
                for line in stdout.lines().filter(|l| l.contains("[B4B5Scanner]")) {
                    println!("{line}");
                }
            }
            return;
        }
        let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
        let out = crate_dir.join(format!("../../scratch/carrier-scan-{}", std::process::id()));
        let src = out.join("src");
        let classes = out.join("classes");
        std::fs::create_dir_all(&classes).unwrap();

        fn write_java(base: &Path, rel: &str, content: &str) -> PathBuf {
            let path = base.join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, content).unwrap();
            path
        }

        let mut sources = Vec::new();
        fn java_sources(dir: &Path, out: &mut Vec<PathBuf>) {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    if path.ends_with("mixin/impl") || path.ends_with("logging/impl") {
                        continue;
                    }
                    java_sources(&path, out);
                } else if path.extension().is_some_and(|e| e == "java") {
                    out.push(path);
                }
            }
        }
        java_sources(&crate_dir.join("java/decaf/rt"), &mut sources);

        sources.push(crate_dir.join("tests/oracle/CustomValueAudit.java"));

        // External non-shim library classes (NOT in Facts).
        sources.push(write_java(
            &src,
            "com/mojang/brigadier/arguments/ArgumentType.java",
            r#"package com.mojang.brigadier.arguments;
public interface ArgumentType<T> {
    T parse(String input);
    default String getExamples() { return "LEAKED_BRIGADIER_DEFAULT"; }
}"#,
        ));
        sources.push(write_java(
            &src,
            "com/mojang/datafixers/DataFixStateless.java",
            r#"package com.mojang.datafixers;
public abstract class DataFixStateless {
    public String getRule() { return "LEAKED_NON_SHIM_SUPER_CONCRETE"; }
    public abstract String fixName();
}"#,
        ));
        sources.push(write_java(
            &src,
            "com/mojang/datafixers/StatefulExternalBase.java",
            r#"package com.mojang.datafixers;
public abstract class StatefulExternalBase {
    private int externalState = 42;
    public int readState() { return externalState; }
}"#,
        ));

        // Synthetic shim classes (inserted into Facts below).
        sources.push(write_java(
            &src,
            "net/minecraft/commands/BrigadierShim.java",
            r#"package net.minecraft.commands;
import com.mojang.brigadier.arguments.ArgumentType;
public class BrigadierShim implements ArgumentType<Object> {
    public Object parse(String input) { return null; }
}"#,
        ));
        sources.push(write_java(
            &src,
            "net/minecraft/util/datafix/StatelessFixShim.java",
            r#"package net.minecraft.util.datafix;
import com.mojang.datafixers.DataFixStateless;
public class StatelessFixShim extends DataFixStateless {
    public String fixName() { return "shim"; }
}"#,
        ));
        sources.push(write_java(
            &src,
            "net/minecraft/util/datafix/StatefulFixShim.java",
            r#"package net.minecraft.util.datafix;
import com.mojang.datafixers.StatefulExternalBase;
public class StatefulFixShim extends StatefulExternalBase {}"#,
        ));
        sources.push(write_java(
            &src,
            "net/minecraft/network/SafeFinalShim.java",
            r#"package net.minecraft.network;
public final class SafeFinalShim {
    public String tag() { return "ok"; }
    public String toString() { return "shim"; }
    public boolean equals(Object o) { return false; }
    public int hashCode() { return 0; }
}"#,
        ));
        sources.push(write_java(
            &src,
            "net/minecraft/network/UnsafeFinalObjectInheritShim.java",
            r#"package net.minecraft.network;
public final class UnsafeFinalObjectInheritShim {
    public String tag() { return "no_obj_overrides"; }
}"#,
        ));
        sources.push(write_java(
            &src,
            "net/minecraft/network/JavacRecordShim.java",
            r#"package net.minecraft.network;
public record JavacRecordShim(String id) {}"#,
        ));
        sources.push(write_java(
            &src,
            "net/minecraft/network/ShimGenRecordShim.java",
            r#"package net.minecraft.network;
public record ShimGenRecordShim(String id) {}"#,
        ));
        sources.push(write_java(
            &src,
            "net/minecraft/network/UnsafeFinalStatefulShim.java",
            r#"package net.minecraft.network;
import com.mojang.datafixers.StatefulExternalBase;
public final class UnsafeFinalStatefulShim extends StatefulExternalBase {}"#,
        ));
        sources.push(write_java(
            &src,
            "net/minecraft/network/UnsafeFinalDefaultShim.java",
            r#"package net.minecraft.network;
import java.util.function.Predicate;
public final class UnsafeFinalDefaultShim implements Predicate<Object> {
    public boolean test(Object o) { return false; }
}"#,
        ));
        // B4 two-session GrandBase epoch fixture: GrandBase is a shim in session 1 and a non-shim
        // external ancestor in session 2 on the same JVM without calling Carriers.reset().
        sources.push(write_java(
            &src,
            "com/example/GrandBase.java",
            r#"package com.example;
public class GrandBase {
    public String grandMethod() { return "LEAKED_GRAND_BASE"; }
}"#,
        ));
        sources.push(write_java(
            &src,
            "net/minecraft/world/MidShim.java",
            r#"package net.minecraft.world;
import com.example.GrandBase;
public class MidShim extends GrandBase {}"#,
        ));
        sources.push(write_java(
            &src,
            "net/minecraft/world/LeafShim.java",
            r#"package net.minecraft.world;
public class LeafShim extends MidShim {}"#,
        ));

        sources.push(write_java(
            &src,
            "decaf/rt/B4B5Scanner.java",
            r##"package decaf.rt;
import java.lang.constant.ClassDesc;
import java.lang.invoke.MethodHandles;
import java.lang.reflect.*;
import java.util.*;
import java.util.concurrent.CompletableFuture;

public final class B4B5Scanner {
    public enum SmallEnum { ONLY }

    public static void runSynthetic() throws Exception {
        String[] shims = new String[] {
            "net/minecraft/commands/BrigadierShim",
            "net/minecraft/util/datafix/StatelessFixShim",
            "net/minecraft/util/datafix/StatefulFixShim",
            "net/minecraft/network/SafeFinalShim",
            "net/minecraft/network/UnsafeFinalObjectInheritShim",
            "net/minecraft/network/JavacRecordShim",
            "net/minecraft/network/ShimGenRecordShim",
            "net/minecraft/network/UnsafeFinalStatefulShim",
            "net/minecraft/network/UnsafeFinalDefaultShim"
        };

        // 1. Verify Carriers.isShimClass reflects Facts accurately.
        if (!Carriers.isShimClass("net/minecraft/commands/BrigadierShim")) {
            throw new AssertionError("BrigadierShim must be a shim");
        }
        if (Carriers.isShimClass("com/mojang/brigadier/arguments/ArgumentType")) {
            throw new AssertionError("ArgumentType must NOT be a shim");
        }
        if (Carriers.isShimClass("com/mojang/datafixers/DataFixStateless")) {
            throw new AssertionError("DataFixStateless must NOT be a shim");
        }

        // 2. B4: BrigadierShim#getExamples and StatelessFixShim#getRule are overridden on carrier;
        //    StatefulFixShim refuses carrier generation (null).
        Object brig = Carriers.make("net/minecraft/commands/BrigadierShim", true, new String[0], new boolean[0], true);
        if (brig == null) throw new AssertionError("B4: BrigadierShim carrier must generate");
        if (brig.getClass().getMethod("getExamples").getDeclaringClass() != brig.getClass()) {
            throw new AssertionError("B4: BrigadierShim#getExamples must be overridden on carrier");
        }
        Object fix = Carriers.make("net/minecraft/util/datafix/StatelessFixShim", true, new String[0], new boolean[0], true);
        if (fix == null) throw new AssertionError("B4: StatelessFixShim carrier must generate");
        if (fix.getClass().getMethod("getRule").getDeclaringClass() != fix.getClass()) {
            throw new AssertionError("B4: StatelessFixShim#getRule must be overridden on carrier");
        }
        Object stateful = Carriers.make("net/minecraft/util/datafix/StatefulFixShim", true, new String[0], new boolean[0], true);
        if (stateful != null) {
            throw new AssertionError("B4: StatefulFixShim (stateful external superclass) must return null");
        }

        // 3. R5 B3: stateful JDK class CompletableFuture MUST be refused by Carriers.make (wildcard removed).
        Object cfCarrier = Carriers.make("java/util/concurrent/CompletableFuture", false, new String[0], new boolean[0], true);
        if (cfCarrier != null) {
            throw new AssertionError("R5 B3: CompletableFuture carrier must return null (no JDK/$$Impl wildcard)");
        }

        // 4. Scan every synthetic shim for zero leaks.
        scanShimList(shims, false);

        // 5. R5 B2: isSafeFinalShim requires shim-declared Facts bridge overrides of toString/equals/hashCode.
        if (!Carriers.isSafeFinalShim("net/minecraft/network/SafeFinalShim")) {
            throw new AssertionError("B2: SafeFinalShim (Facts toString/equals/hashCode) must be admitted");
        }
        if (!Carriers.isSafeFinalShim("net/minecraft/network/ShimGenRecordShim")) {
            throw new AssertionError("B2: ShimGenRecordShim (Facts toString/equals/hashCode) must be admitted");
        }
        if (Carriers.isSafeFinalShim("net/minecraft/network/UnsafeFinalObjectInheritShim")) {
            throw new AssertionError("B2: UnsafeFinalObjectInheritShim (inherits Object toString/equals/hashCode) must be rejected");
        }
        if (Carriers.isSafeFinalShim("net/minecraft/network/JavacRecordShim")) {
            throw new AssertionError("B2: JavacRecordShim (javac ObjectMethods, no Facts bridge overrides) must be rejected");
        }
        if (Carriers.isSafeFinalShim("net/minecraft/network/UnsafeFinalStatefulShim")) {
            throw new AssertionError("B2: UnsafeFinalStatefulShim must be rejected");
        }
        if (Carriers.isSafeFinalShim("net/minecraft/network/UnsafeFinalDefaultShim")) {
            throw new AssertionError("B2: UnsafeFinalDefaultShim must be rejected");
        }
        if (Carriers.isSafeFinalShim("net/minecraft/commands/BrigadierShim")) {
            throw new AssertionError("B2: non-final shim must be rejected");
        }

        // 6. NB2: negative restartIndex throws IllegalArgumentException, removed EnumDesc is skipped cleanly.
        Object switchTarget = new Object();
        try {
            Carriers.typeSwitch(switchTarget, -1, MethodHandles.lookup(), new Object[0]);
            throw new AssertionError("NB2: negative restartIndex must throw IllegalArgumentException");
        } catch (IllegalArgumentException expected) {}

        var missing = Enum.EnumDesc.of(ClassDesc.of(SmallEnum.class.getName()), "REMOVED_CONSTANT");
        int idx = Carriers.typeSwitch(switchTarget, 0, MethodHandles.lookup(), new Object[] { missing, Object.class });
        if (idx != 1) {
            throw new AssertionError("NB2: expected fallback to Object.class at index 1, got " + idx);
        }
    }

    /** R5 B4: returns the carrier class name for LeafShim and asserts whether grandMethod is overridden on it. */
    public static String checkGrandBaseSession(boolean expectOverridden) throws Exception {
        Object leaf = Carriers.make("net/minecraft/world/LeafShim", true, new String[0], new boolean[0], true);
        if (leaf == null) throw new AssertionError("LeafShim carrier must generate");
        Class<?> carrier = leaf.getClass();
        Class<?> decl = carrier.getMethod("grandMethod").getDeclaringClass();
        if (expectOverridden && decl != carrier) {
            throw new AssertionError("R5 B4: GrandBase is non-shim in session 2, so grandMethod must be overridden on carrier (got " + decl.getName() + ")");
        }
        if (!expectOverridden && decl == carrier) {
            throw new AssertionError("R5 B4: GrandBase is a shim in session 1, so grandMethod should inherit from GrandBase");
        }
        return carrier.getName();
    }

    static Object savedS1Carrier;
    static Object savedS1ExactShim;

    public static void saveCrossSessionHandles(Object carrier, Object exactShim) {
        savedS1Carrier = carrier;
        savedS1ExactShim = exactShim;
    }

    public static void checkStaleCrossSessionRefused() {
        // R7 B4(b): stale Session-1 UnknownClassCarrier must refuse on getClass/checkcast/instanceof
        // (never short-circuiting as HostKind::JarObject and leaking decaf.impl.carrier.*).
        boolean threwGetClass = false;
        try {
            Carriers.checkGetClass(savedS1Carrier);
        } catch (Refused expected) {
            threwGetClass = true;
        }
        if (!threwGetClass) {
            throw new AssertionError("R7 B4b: stale Session-1 carrier checkGetClass did not refuse");
        }
        boolean threwCheckCast = false;
        try {
            Carriers.checkCast(savedS1Carrier, "net/minecraft/world/LeafShim");
        } catch (Refused expected) {
            threwCheckCast = true;
        }
        if (!threwCheckCast) {
            throw new AssertionError("R7 B4b: stale Session-1 carrier checkCast did not refuse");
        }
        boolean threwInstanceOf = false;
        try {
            Carriers.unknownInstanceOf(savedS1Carrier, "net/minecraft/world/LeafShim");
        } catch (Refused expected) {
            threwInstanceOf = true;
        }
        if (!threwInstanceOf) {
            throw new AssertionError("R7 B4b: stale Session-1 carrier instanceOf did not refuse");
        }
        // R7 B4(b): stale Session-1 exact-shim object must also refuse when linked in Session 2.
        boolean threwExact = false;
        try {
            Bridge.linkHandle(savedS1ExactShim);
        } catch (Refused expected) {
            threwExact = true;
        }
        if (!threwExact) {
            throw new AssertionError("R7 B4b: stale Session-1 exact shim linkHandle did not refuse");
        }
        savedS1Carrier = null;
        savedS1ExactShim = null;
    }

    public static boolean isReaperAlive() {
        for (Thread t : Thread.getAllStackTraces().keySet()) {
            if ("decaf-handle-reaper".equals(t.getName())) {
                return t.isAlive();
            }
        }
        return false;
    }

    /**
     * Deterministically make the static REAPER observe a collected Entry (with current tableEpoch)
     * while LIFECYCLE == QUIESCED and closed == false, so release(e.id) throws Refused.
     * With the R7 B4(a) fix, REAPER continues instead of terminating.
     */
    public static void triggerReaperDuringQuiesce() throws Exception {
        for (int i = 0; i < 16; i++) {
            Bridge.adopt(new Object());
        }
        long deadline = System.nanoTime() + java.util.concurrent.TimeUnit.SECONDS.toNanos(5);
        while (Bridge.identityEntries() > 0 && System.nanoTime() < deadline) {
            System.gc();
            Thread.sleep(20);
        }
        // Give REAPER a brief window to finish its release(e.id) catch block.
        Thread.sleep(50);
    }

    public static void checkSession2ReapingWorks() throws Exception {
        if (!isReaperAlive()) {
            throw new AssertionError("R7 B4a: static Bridge.REAPER died between sessions");
        }
        int before = Bridge.identityEntries();
        for (int i = 0; i < 64; i++) {
            Bridge.linkHandle(new Object());
        }
        int peak = Bridge.identityEntries();
        if (peak <= before) {
            throw new AssertionError("expected identityEntries to grow: before=" + before + " peak=" + peak);
        }
        long deadline = System.nanoTime() + java.util.concurrent.TimeUnit.SECONDS.toNanos(5);
        while (Bridge.identityEntries() > before && System.nanoTime() < deadline) {
            System.gc();
            Thread.sleep(20);
        }
        int after = Bridge.identityEntries();
        if (after > before) {
            throw new AssertionError("R7 B4a: Session-2 handles were not reaped (before=" + before
                    + " peak=" + peak + " after=" + after + ", reaperAlive=" + isReaperAlive() + ")");
        }
    }

    /** R5 B3: verify real CompletableFuture behavior (not allocateInstance). */
    public static void checkRealCompletableFuture(Object obj) {
        if (obj == null || obj.getClass() != CompletableFuture.class) {
            throw new AssertionError("expected exact java.util.concurrent.CompletableFuture, got " + obj);
        }
        @SuppressWarnings("unchecked")
        CompletableFuture<Object> cf = (CompletableFuture<Object>) obj;
        if (cf.isDone()) throw new AssertionError("fresh DeferredWork future must not be done yet");
        CompletableFuture<Void> all = CompletableFuture.allOf(cf);
        if (all.isDone()) throw new AssertionError("allOf(uncompleted) must not be done yet");
        cf.complete("ok");
        if (!all.isDone()) throw new AssertionError("allOf must complete once future completes");
    }

    private static void checkNoUnguardedNonShimDefaults(Class<?> cls, String internal, String label) {
        checkNoUnguardedNonShimDefaults(cls, internal, label, Set.of());
    }

    /** As above, except the defaults in {@code realInherited} ("iface#name(desc)ret", internal
     * names): the ones the real class inherits too (bridge::REAL_INHERITED_DEFAULTS). The
     * descriptor is part of the key, so an overload of an exempt default is still refused. */
    private static void checkNoUnguardedNonShimDefaults(Class<?> cls, String internal, String label,
            Set<String> realInherited) {
        ArrayDeque<Class<?>> q = new ArrayDeque<>();
        Set<Class<?>> seenIfaces = new HashSet<>();
        for (Class<?> c = cls; c != null && c != Object.class; c = c.getSuperclass()) {
            for (Class<?> i : c.getInterfaces()) {
                if (seenIfaces.add(i)) q.add(i);
            }
        }
        while (!q.isEmpty()) {
            Class<?> iface = q.poll();
            for (Class<?> supIface : iface.getInterfaces()) {
                if (seenIfaces.add(supIface)) q.add(supIface);
            }
            if (Carriers.isShim(iface)) continue;
            for (Method m : iface.getDeclaredMethods()) {
                int mm = m.getModifiers();
                String key = iface.getName().replace('.', '/') + "#" + m.getName()
                        + java.lang.invoke.MethodType.methodType(m.getReturnType(), m.getParameterTypes())
                                .toMethodDescriptorString();
                if (m.isDefault() && !Modifier.isStatic(mm) && !Modifier.isPrivate(mm)
                        && !realInherited.contains(key)) {
                    throw new AssertionError("Allowlist " + label + " shim leaked default: "
                            + internal + " -> " + iface.getName() + "#" + m.getName());
                }
            }
        }
    }

    public static void auditAllowlist(String[] objOverridden, String[] identityObject) {
        auditAllowlist(objOverridden, identityObject, new String[0]);
    }

    /** {@code realInherited}: "class|iface#name" rows of bridge::REAL_INHERITED_DEFAULTS. */
    public static void auditAllowlist(String[] objOverridden, String[] identityObject,
            String[] realInherited) {
        java.util.Map<String, Set<String>> exempt = new java.util.HashMap<>();
        for (String row : realInherited) {
            String[] parts = row.split("\\|", 2);
            exempt.computeIfAbsent(parts[0], k -> new HashSet<>()).add(parts[1]);
        }
        int checkedObj = 0;
        int checkedIdent = 0;
        for (String internal : objOverridden) {
            if (!Carriers.isShimClass(internal)) continue;
            Class<?> cls;
            try {
                cls = Class.forName(internal.replace('/', '.'), false, B4B5Scanner.class.getClassLoader());
            } catch (Throwable missing) {
                throw new AssertionError("Allowlist Object-overridden shim failed to load: " + internal, missing);
            }
            checkedObj++;
            for (Class<?> s = cls.getSuperclass(); s != null && s != Object.class; s = s.getSuperclass()) {
                if (s != Record.class && !Carriers.isShim(s)) {
                    throw new AssertionError("Allowlist non-shim super: " + internal + " -> " + s.getName());
                }
            }
            if ((internal.equals("net/minecraft/network/chat/Style")
                    || internal.equals("net/minecraft/network/chat/TextColor"))
                    && !Carriers.isChatValueShim(cls)) {
                throw new AssertionError("Unaudited chat value shim: " + internal);
            }
            if (internal.equals("net/minecraft/resources/FileToIdConverter")
                    && !Carriers.isJsonConverterShim(cls)) {
                throw new AssertionError("JSON converter shim failed its record audit");
            }
            boolean registration = internal.equals("net/minecraft/server/permissions/PermissionProviderCheck");
            if (registration ? !Carriers.isRegistrationShim(cls)
                    : Modifier.isFinal(cls.getModifiers()) && !Carriers.isSafeFinalShim(internal)) {
                throw new AssertionError("Allowlist final shim failed isSafeFinalShim: " + internal);
            }
            // NB3: walk transitive non-shim interface defaults for EVERY Object-overridden entry,
            // not only final ones.
            if (registration) {
                checkNoUnguardedNonShimDefaults(cls, internal, "Object-overridden", Set.of(
                        "java/util/function/Predicate#and(Ljava/util/function/Predicate;)Ljava/util/function/Predicate;",
                        "java/util/function/Predicate#or(Ljava/util/function/Predicate;)Ljava/util/function/Predicate;",
                        "java/util/function/Predicate#negate()Ljava/util/function/Predicate;"));
            } else {
                checkNoUnguardedNonShimDefaults(cls, internal, "Object-overridden",
                        exempt.getOrDefault(internal, Set.of()));
            }
            for (String[] m : new String[][] {
                {"toString", "()Ljava/lang/String;"},
                {"equals", "(Ljava/lang/Object;)Z"},
                {"hashCode", "()I"}
            }) {
                boolean declared = false;
                for (Class<?> c = cls; c != null && c != Object.class; c = c.getSuperclass()) {
                    if (Carriers.isShim(c) && Carriers.shimDeclaresMethod(c.getName().replace('.', '/'), m[0], m[1])) {
                        declared = true;
                        break;
                    }
                }
                if (!declared) {
                    throw new AssertionError("Allowlist Object-overridden shim missing Facts " + m[0] + ": " + internal);
                }
            }
        }
        for (String internal : identityObject) {
            if (!Carriers.isShimClass(internal)) continue;
            Class<?> cls;
            try {
                cls = Class.forName(internal.replace('/', '.'), false, B4B5Scanner.class.getClassLoader());
            } catch (Throwable missing) {
                throw new AssertionError("Allowlist identity shim failed to load: " + internal, missing);
            }
            checkedIdent++;
            for (Class<?> s = cls.getSuperclass(); s != null && s != Object.class; s = s.getSuperclass()) {
                if (!Carriers.isShim(s)) {
                    throw new AssertionError("Allowlist identity shim non-shim super: " + internal + " -> " + s.getName());
                }
            }
            checkNoUnguardedNonShimDefaults(cls, internal, "identity",
                    exempt.getOrDefault(internal, Set.of()));
        }
        // Explicitly assert FMLLoader (if present in this pack) is rejected by isSafeFinalShim
        // (it inherits Object's toString/equals/hashCode, so it is only admitted via
        // EXACT_SHIM_IDENTITY_OBJECT as a verified pinned singleton).
        if (Carriers.isShimClass("net/neoforged/fml/loading/FMLLoader")
                && Carriers.isSafeFinalShim("net/neoforged/fml/loading/FMLLoader")) {
            throw new AssertionError("R5 B2: FMLLoader must be rejected by isSafeFinalShim");
        }
        System.out.println("[B4B5Scanner] allowlistAudited objOverridden=" + checkedObj + " identityObject=" + checkedIdent);
    }

    public static void scanShimList(String[] shimNames, boolean verbose) {
        int carrierable = 0;
        int generated = 0;
        int refused = 0;
        int missingDeps = 0;
        int finalAdmitted = 0;
        int finalRejected = 0;
        for (String internal : shimNames) {
            Class<?> cls;
            try {
                cls = Class.forName(internal.replace('/', '.'), false, B4B5Scanner.class.getClassLoader());
            } catch (Throwable missing) {
                missingDeps++;
                continue;
            }
            if (cls.isEnum() || cls.isAnnotation() || cls.isHidden()) continue;
            int mods = cls.getModifiers();
            if (Modifier.isFinal(mods) && !cls.isInterface()) {
                if (Carriers.isSafeFinalShim(internal)) {
                    finalAdmitted++;
                    // Double-check invariant: no non-shim superclass except Record/Object,
                    // Facts-declared toString/equals/hashCode, and zero unguarded non-shim defaults.
                    for (Class<?> s = cls.getSuperclass(); s != null && s != Object.class; s = s.getSuperclass()) {
                        if (s != Record.class && !Carriers.isShim(s)) {
                            throw new AssertionError("B2 LEAKED non-shim super on admitted final shim: " + internal + " -> " + s.getName());
                        }
                    }
                    try {
                        for (Method m : cls.getMethods()) {
                            int mm = m.getModifiers();
                            if (Modifier.isStatic(mm) || m.getDeclaringClass() == Object.class) continue;
                            Class<?> decl = m.getDeclaringClass();
                            if (decl.isInterface() && m.isDefault() && !Carriers.isShim(decl)) {
                                throw new AssertionError("B2 LEAKED default on admitted final shim: " + internal + " -> " + decl.getName() + "#" + m.getName());
                            }
                        }
                    } catch (Throwable missing) {
                        missingDeps++;
                    }
                } else {
                    finalRejected++;
                }
                continue;
            }
            if (!Modifier.isPublic(mods) || cls.isSealed()) continue;
            carrierable++;
            Object inst = Carriers.make(internal, true, new String[0], new boolean[0], true);
            if (inst == null) {
                refused++;
                continue;
            }
            generated++;
            Class<?> carrier = inst.getClass();
            Method[] methods;
            try {
                methods = carrier.getMethods();
            } catch (Throwable missing) {
                missingDeps++;
                continue;
            }
            for (Method m : methods) {
                int mm = m.getModifiers();
                if (Modifier.isStatic(mm) || m.getDeclaringClass() == Object.class) continue;
                Class<?> decl = m.getDeclaringClass();
                if (decl == carrier || Carriers.isShim(decl)) continue;
                if (decl.isInterface() && m.isDefault()) {
                    throw new AssertionError("B4 LEAKED default: " + internal + " -> " + decl.getName() + "#" + m.getName());
                }
                if (!decl.isInterface()) {
                    throw new AssertionError("B4 LEAKED non-shim super method: " + internal + " -> " + decl.getName() + "#" + m.getName());
                }
            }
        }
        if (verbose) {
            System.out.println("[B4B5Scanner] carrierable=" + carrierable
                    + " generated=" + generated + " refused=" + refused
                    + " missingDeps=" + missingDeps
                    + " finalAdmitted=" + finalAdmitted + " finalRejected=" + finalRejected);
        }
    }
} // B4B5Scanner: not a bare closing brace (vendor_hotspot ends a test module there)
"##,
        ));

        let mut javac = Command::new("javac");
        javac.args(["--release", "25", "-d"]).arg(&classes);
        for path in &sources {
            javac.arg(path);
        }
        let status = javac.output().unwrap();
        assert!(
            status.status.success(),
            "javac failed:\n{}",
            String::from_utf8_lossy(&status.stderr)
        );

        // Fallback stubs for standalone unit test runs without DECAF_SCAN_SHIMS_JAR; appended
        // AFTER any external shims jar on the classpath so real 70d9b323f shims always win.
        let fallback_src = out.join("fallback_src");
        let fallback_classes = out.join("fallback_classes");
        std::fs::create_dir_all(&fallback_classes).unwrap();
        let fallback_sources = [
            write_java(
                &fallback_src,
                "net/minecraft/resources/ResourceKey.java",
                "package net.minecraft.resources; public class ResourceKey<T> {}",
            ),
            write_java(
                &fallback_src,
                "net/minecraft/network/protocol/common/custom/CustomPacketPayload.java",
                "package net.minecraft.network.protocol.common.custom; public interface CustomPacketPayload { final record TypeAndCodec<B, T>(Object type, Object codec) {} }",
            ),
        ];
        let mut fb_javac = Command::new("javac");
        fb_javac
            .args(["--release", "25", "-d"])
            .arg(&fallback_classes);
        for path in &fallback_sources {
            fb_javac.arg(path);
        }
        let fb_status = fb_javac.output().unwrap();
        assert!(
            fb_status.status.success(),
            "fallback javac failed:\n{}",
            String::from_utf8_lossy(&fb_status.stderr)
        );

        let mut cp_parts = vec![classes.to_string_lossy().into_owned()];
        let external_shims: Vec<String> = match std::env::var("DECAF_SCAN_SHIMS_JAR") {
            Ok(jar_path) if !jar_path.is_empty() => {
                cp_parts.push(jar_path.clone());
                if let Ok(libs_cp) = std::env::var("DECAF_SCAN_LIBS_CP")
                    && !libs_cp.is_empty()
                {
                    cp_parts.push(libs_cp);
                }
                let list = Command::new("jar")
                    .args(["tf", &jar_path])
                    .output()
                    .expect("jar tf");
                assert!(list.status.success(), "jar tf failed on {jar_path}");
                String::from_utf8_lossy(&list.stdout)
                    .lines()
                    .filter_map(|line| {
                        let trimmed = line.trim();
                        if trimmed.ends_with(".class") && !trimmed.ends_with("module-info.class") {
                            Some(trimmed.trim_end_matches(".class").to_owned())
                        } else {
                            None
                        }
                    })
                    .collect()
            }
            _ => Vec::new(),
        };
        cp_parts.push(fallback_classes.to_string_lossy().into_owned());

        use decaf_hotspot::vm::{Vm, VmConfig};
        let cp = cp_parts.join(":");
        let mut config = VmConfig::from_env(&cp).unwrap();
        config
            .options
            .push("--enable-native-access=ALL-UNNAMED".into());
        let vm = Vm::create(&config).unwrap();
        let mut attachment = vm.attach().unwrap();
        // SAFETY: all JNI references are released before detaching.
        let mut env = unsafe { attachment.raw_env() };

        let result = super::super::scope(&mut env, |env| -> Result<(), String> {
            crate::sandbox::register(env)?;
            // Session 1: synthetic checks + GrandBase AS A SHIM.
            let mut facts1 = Facts::default();
            for name in [
                "net/minecraft/commands/BrigadierShim",
                "net/minecraft/util/datafix/StatelessFixShim",
                "net/minecraft/util/datafix/StatefulFixShim",
                "net/minecraft/network/SafeFinalShim",
                "net/minecraft/network/UnsafeFinalObjectInheritShim",
                "net/minecraft/network/JavacRecordShim",
                "net/minecraft/network/ShimGenRecordShim",
                "net/minecraft/network/UnsafeFinalStatefulShim",
                "net/minecraft/network/UnsafeFinalDefaultShim",
                "com/example/GrandBase",
                "net/minecraft/world/MidShim",
                "net/minecraft/world/LeafShim",
            ] {
                facts1.insert_class(name, Shim::default());
            }
            // Push Facts bridge-stub declarations for SafeFinalShim and ShimGenRecordShim ONLY
            // (not UnsafeFinalObjectInheritShim and not JavacRecordShim).
            for owner in [
                "net/minecraft/network/SafeFinalShim",
                "net/minecraft/network/ShimGenRecordShim",
            ] {
                facts1.push_member(false, false, owner, "toString", "()Ljava/lang/String;");
                facts1.push_member(false, false, owner, "equals", "(Ljava/lang/Object;)Z");
                facts1.push_member(false, false, owner, "hashCode", "()I");
            }
            let host1 = StdHost::with_counted_history().with_environment_type("SERVER");
            let state1 = State::try_new(host1, facts1)?;
            let session1 = super::super::install(state1);

            // Re-entrancy check: Carriers.isShimClass must answer cleanly while STATE is locked.
            let is_shim_under_lock = with(|_| {
                let s = env
                    .new_string("net/minecraft/commands/BrigadierShim")
                    .unwrap();
                env.call_static_method(
                    "decaf/rt/Carriers",
                    "isShimClass",
                    "(Ljava/lang/String;)Z",
                    &[JValue::Object(&s)],
                )
                .unwrap()
                .z()
                .unwrap()
            });
            assert!(
                is_shim_under_lock,
                "Carriers.isShimClass must succeed while STATE is held"
            );

            env.call_static_method("decaf/rt/B4B5Scanner", "runSynthetic", "()V", &[])
                .map_err(|_| crate::java_error(env))?;

            // R5 B3: verify HostKind::DeferredWork encodes as a real JDK CompletableFuture (no allocateInstance).
            let cf = with(|s| {
                s.encode_value(
                    env,
                    Value::Host(HostRef::new(HostKind::DeferredWork, "1")),
                    "Ljava/util/concurrent/CompletableFuture;",
                )
            })
            .map_err(|e| format!("DeferredWork encode failed: {e:?}"))?;
            env.call_static_method(
                "decaf/rt/B4B5Scanner",
                "checkRealCompletableFuture",
                "(Ljava/lang/Object;)V",
                &[JValue::Object(&cf)],
            )
            .map_err(|_| crate::java_error(env))?;
            env.delete_local_ref(cf).unwrap();

            // R5 B4 session 1: GrandBase IS a shim, so LeafShim carrier inherits grandMethod from GrandBase.
            let s1_carrier = env
                .call_static_method(
                    "decaf/rt/B4B5Scanner",
                    "checkGrandBaseSession",
                    "(Z)Ljava/lang/String;",
                    &[JValue::Bool(0)],
                )
                .map_err(|_| crate::java_error(env))?
                .l()
                .unwrap();
            let s1_name: String = env.get_string(&JString::from(s1_carrier)).unwrap().into();

            // R7 B2: raw legacy Value::Ref declared as an allow-listed final record
            // (`CustomPacketPayload$TypeAndCodec`) must NEVER reach bare `alloc_object`.
            {
                let legacy_ref = Value::Ref(Some(
                    "net/minecraft/network/protocol/common/custom/CustomPacketPayload$TypeAndCodec#demo"
                        .to_owned(),
                ));
                let encoded = with(|s| {
                    s.encode_value(
                        env,
                        legacy_ref,
                        "Lnet/minecraft/network/protocol/common/custom/CustomPacketPayload$TypeAndCodec;",
                    )
                });
                assert!(
                    encoded.is_err(),
                    "R7 B2: raw Value::Ref must never bare-allocate a final allow-listed class"
                );
            }

            // R7 B4(b): save a Session-1 UnknownClassCarrier AND an exact-shim (`ResourceKey`) in
            // parent-loader statics before Session 1 drops, so Session 2 can verify both refuse.
            let leaf_name = env.new_string("net/minecraft/world/LeafShim").unwrap();
            let empty_str_arr = env
                .new_object_array(0, "java/lang/String", JObject::null())
                .unwrap();
            let empty_bool_arr = env.new_boolean_array(0).unwrap();
            let s1_carrier_obj = env
                .call_static_method(
                    "decaf/rt/Carriers",
                    "make",
                    "(Ljava/lang/String;Z[Ljava/lang/String;[ZZ)Ljava/lang/Object;",
                    &[
                        JValue::Object(&leaf_name),
                        JValue::Bool(1),
                        JValue::Object(&empty_str_arr),
                        JValue::Object(&empty_bool_arr),
                        JValue::Bool(1),
                    ],
                )
                .map_err(|_| crate::java_error(env))?
                .l()
                .unwrap();
            env.delete_local_ref(leaf_name).unwrap();
            env.delete_local_ref(empty_str_arr).unwrap();
            env.delete_local_ref(empty_bool_arr).unwrap();
            let rk_cls = env
                .find_class("net/minecraft/resources/ResourceKey")
                .map_err(|_| crate::java_error(env))?;
            let s1_exact_obj = env
                .alloc_object(&rk_cls)
                .map_err(|_| crate::java_error(env))?;
            env.delete_local_ref(rk_cls).unwrap();
            env.call_static_method(
                "decaf/rt/B4B5Scanner",
                "saveCrossSessionHandles",
                "(Ljava/lang/Object;Ljava/lang/Object;)V",
                &[
                    JValue::Object(&s1_carrier_obj),
                    JValue::Object(&s1_exact_obj),
                ],
            )
            .map_err(|_| crate::java_error(env))?;
            env.delete_local_ref(s1_carrier_obj).unwrap();
            env.delete_local_ref(s1_exact_obj).unwrap();

            // Keep a strong local ref adopted in session 1 so Bridge.IDS is guaranteed non-empty
            // before Installation::drop and before session 2's install() clears it.
            let s1_obj = env.new_string("session1-handle").unwrap();
            let _ = env
                .call_static_method(
                    "decaf/rt/Bridge",
                    "adopt",
                    "(Ljava/lang/Object;)J",
                    &[JValue::Object(&s1_obj)],
                )
                .map_err(|_| crate::java_error(env))?;
            let entries_before = env
                .call_static_method("decaf/rt/Bridge", "identityEntries", "()I", &[])
                .map_err(|_| crate::java_error(env))?
                .i()
                .unwrap();
            assert!(
                entries_before > 0,
                "expected session 1 to populate Bridge.IDS, got {entries_before}"
            );
            drop(session1);
            let entries_after_drop = env
                .call_static_method("decaf/rt/Bridge", "identityEntries", "()I", &[])
                .map_err(|_| crate::java_error(env))?
                .i()
                .unwrap();
            assert_eq!(
                entries_after_drop, 0,
                "R6 NB: Installation::drop must clear Bridge.IDS"
            );

            // R7 B4(a): deterministically cause REAPER to invoke release() while quiesced
            // (LIFECYCLE == QUIESCED, closed == false) so any premature `return;` on Refused kills
            // the static REAPER before Session 2 starts.
            env.call_static_method(
                "decaf/rt/B4B5Scanner",
                "triggerReaperDuringQuiesce",
                "()V",
                &[],
            )
            .map_err(|_| crate::java_error(env))?;

            // Also verify installing a fresh session clears pre-existing Bridge.IDS entries.
            let _ = env
                .call_static_method(
                    "decaf/rt/Bridge",
                    "adopt",
                    "(Ljava/lang/Object;)J",
                    &[JValue::Object(&s1_obj)],
                )
                .map_err(|_| crate::java_error(env))?;
            let entries_pre_install = env
                .call_static_method("decaf/rt/Bridge", "identityEntries", "()I", &[])
                .map_err(|_| crate::java_error(env))?
                .i()
                .unwrap();
            assert!(
                entries_pre_install > 0,
                "expected Bridge.IDS populated before install(state2)"
            );

            // R5 B4 session 2 (SAME JVM, NO Carriers.reset()): GrandBase is NO LONGER in Facts!
            // FACTS_EPOCH bump MUST clear Carriers.CACHE so LeafShim generates a new carrier that
            // overrides grandMethod() instead of reusing session 1's stale carrier.
            let mut facts2 = Facts::default();
            facts2.insert_class("net/minecraft/world/MidShim", Shim::default());
            facts2.insert_class("net/minecraft/world/LeafShim", Shim::default());
            facts2.insert_class("net/minecraft/resources/ResourceKey", Shim::default());
            facts2.insert_class(
                "net/minecraft/world/MissingOnClasspathShim",
                Shim::default(),
            );
            let host2 = StdHost::with_counted_history().with_environment_type("SERVER");
            let state2 = State::try_new(host2, facts2)?;
            let session2 = super::super::install(state2);
            let entries_after = env
                .call_static_method("decaf/rt/Bridge", "identityEntries", "()I", &[])
                .map_err(|_| crate::java_error(env))?
                .i()
                .unwrap();
            assert_eq!(
                entries_after, 0,
                "R6 NB: bridge::install must clear Bridge.IDS (had {entries_pre_install} before, {entries_after} after)"
            );
            env.delete_local_ref(s1_obj).unwrap();

            // R7 B4(b): stale Session-1 carrier and exact-shim objects must refuse in Session 2.
            env.call_static_method(
                "decaf/rt/B4B5Scanner",
                "checkStaleCrossSessionRefused",
                "()V",
                &[],
            )
            .map_err(|_| crate::java_error(env))?;

            // R7 B4(a): static REAPER must still be alive and reap Session-2 handles.
            env.call_static_method(
                "decaf/rt/B4B5Scanner",
                "checkSession2ReapingWorks",
                "()V",
                &[],
            )
            .map_err(|_| crate::java_error(env))?;

            // R6 NB: auditAllowlist MUST fail (not skip) when a Facts-listed class cannot load.
            {
                let str_cls = env.find_class("java/lang/String").unwrap();
                let empty = env.new_object_array(0, &str_cls, JObject::null()).unwrap();
                let missing_arr = env.new_object_array(1, &str_cls, JObject::null()).unwrap();
                let missing_name = env
                    .new_string("net/minecraft/world/MissingOnClasspathShim")
                    .unwrap();
                env.set_object_array_element(&missing_arr, 0, &missing_name)
                    .unwrap();
                env.delete_local_ref(missing_name).unwrap();
                let res = env.call_static_method(
                    "decaf/rt/B4B5Scanner",
                    "auditAllowlist",
                    "([Ljava/lang/String;[Ljava/lang/String;)V",
                    &[JValue::Object(&empty), JValue::Object(&missing_arr)],
                );
                assert!(
                    res.is_err(),
                    "R6 NB: auditAllowlist must fail when an allow-listed class cannot load"
                );
                let _ = env.exception_clear();
                env.delete_local_ref(empty).unwrap();
                env.delete_local_ref(missing_arr).unwrap();
            }
            let s2_carrier = env
                .call_static_method(
                    "decaf/rt/B4B5Scanner",
                    "checkGrandBaseSession",
                    "(Z)Ljava/lang/String;",
                    &[JValue::Bool(1)],
                )
                .map_err(|_| crate::java_error(env))?
                .l()
                .unwrap();
            let s2_name: String = env.get_string(&JString::from(s2_carrier)).unwrap().into();
            assert_ne!(
                s1_name, s2_name,
                "R5 B4: session 2 must generate a fresh carrier class after FACTS_EPOCH bump"
            );
            drop(session2);

            // Optional full scan of real 70d9b323f/{fabric,neoforge}/{shims.jar,facts.txt}.
            if !external_shims.is_empty() {
                let real_facts = match std::env::var("DECAF_SCAN_FACTS_TXT") {
                    Ok(path) if !path.is_empty() => Facts::read(&path)?,
                    _ => {
                        let mut f = Facts::default();
                        for name in &external_shims {
                            f.insert_class(name, Shim::default());
                        }
                        f
                    }
                };
                let host3 = StdHost::with_counted_history().with_environment_type("SERVER");
                let obj_classes = audited_object_classes(&real_facts);
                let state3 = State::try_new(host3, real_facts)?;
                let _session3 = super::super::install(state3);

                let str_cls = env.find_class("java/lang/String").unwrap();
                fn make_arr<'l>(
                    env: &mut JNIEnv<'l>,
                    str_cls: &JClass<'l>,
                    items: &[&str],
                ) -> JObjectArray<'l> {
                    let arr = env
                        .new_object_array(items.len() as i32, str_cls, JObject::null())
                        .unwrap();
                    for (i, item) in items.iter().enumerate() {
                        let js = env.new_string(item).unwrap();
                        env.set_object_array_element(&arr, i as i32, &js).unwrap();
                        env.delete_local_ref(js).unwrap();
                    }
                    arr
                }
                let ident_classes: Vec<&str> = super::super::EXACT_SHIM_IDENTITY_OBJECT
                    .iter()
                    .map(|e| e.class)
                    .collect();
                let inherited: Vec<String> = super::super::REAL_INHERITED_DEFAULTS
                    .iter()
                    .flat_map(|(class, defaults)| {
                        defaults.iter().map(move |d| format!("{class}|{d}"))
                    })
                    .collect();
                let inherited: Vec<&str> = inherited.iter().map(String::as_str).collect();
                let obj_arr = make_arr(env, &str_cls, &obj_classes);
                let ident_arr = make_arr(env, &str_cls, &ident_classes);
                let inherited_arr = make_arr(env, &str_cls, &inherited);
                env.call_static_method(
                    "decaf/rt/CustomValueAudit",
                    "negatives",
                    "([Ljava/lang/String;)V",
                    &[JValue::Object(&inherited_arr)],
                )
                .map_err(|_| crate::java_error(env))?;
                env.call_static_method(
                    "decaf/rt/B4B5Scanner",
                    "auditAllowlist",
                    "([Ljava/lang/String;[Ljava/lang/String;[Ljava/lang/String;)V",
                    &[
                        JValue::Object(&obj_arr),
                        JValue::Object(&ident_arr),
                        JValue::Object(&inherited_arr),
                    ],
                )
                .map_err(|_| crate::java_error(env))?;
                env.delete_local_ref(obj_arr).unwrap();
                env.delete_local_ref(ident_arr).unwrap();
                env.delete_local_ref(inherited_arr).unwrap();

                let ext_refs: Vec<&str> = external_shims.iter().map(String::as_str).collect();
                let arr = make_arr(env, &str_cls, &ext_refs);
                env.call_static_method(
                    "decaf/rt/B4B5Scanner",
                    "scanShimList",
                    "([Ljava/lang/String;Z)V",
                    &[JValue::Object(&arr), JValue::Bool(1)],
                )
                .map_err(|_| crate::java_error(env))?;
                env.delete_local_ref(arr).unwrap();
            }
            Ok(())
        });
        assert!(result.is_ok(), "B4/B5/NB2 scanner failed: {result:?}");
        attachment.detach().unwrap();
        // SAFETY: all references and attachments have been released.
        unsafe { vm.destroy() }.unwrap();
        std::fs::remove_dir_all(out).unwrap();
    }
}

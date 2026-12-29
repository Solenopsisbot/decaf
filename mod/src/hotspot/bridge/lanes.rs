//! Scalar JNI ABI. Register contents are decoded by the linked Java
//! descriptor. No descriptor parsing, JNI object reads or heap argument
//! buffers are needed for a warm primitive/handle call.

use super::hold_causes::{self, Door, Watch};
use super::{
    Backend, Fail, Produced, State, native_call, native_object, null_receiver, object_for_id,
};
use crate::hotspot::bridge::routes::Keeps;
use crate::hotspot::bridge::routes::{Route, RouteKind};
use crate::runtime::Value;
use jni::objects::JClass;
use jni::sys::{jint, jlong, jobject};
use jni::{JNIEnv, NativeMethod};
use std::ffi::c_void;
use std::sync::Arc;

fn handle(state: &super::handles::Handles, id: jlong) -> Result<&Value, Fail> {
    state
        .get(id)
        .ok_or_else(|| Fail::Refuse(format!("stale or unlinked handle {id}")))
}

fn value(handles: &super::handles::Handles, ty: u8, bits: jlong) -> Result<Value, Fail> {
    Ok(match ty {
        b'Z' if matches!(bits, 0 | 1) => Value::Int(bits as i32),
        b'B' | b'C' | b'S' | b'I' => Value::Int(bits as i32),
        b'J' => Value::Long(bits),
        b'F' => Value::Float(f64::from(f32::from_bits(bits as u32))),
        b'D' => Value::Float(f64::from_bits(bits as u64)),
        b'L' | b'[' if bits == 0 => Value::Ref(None),
        b'L' | b'[' => handle(handles, bits)?.clone(),
        _ => return Err(Fail::Refuse("invalid scalar argument".into())),
    })
}

fn bits(ty: u8, result: Value) -> Result<jlong, Fail> {
    Ok(match (ty, result) {
        (b'V', _) => 0,
        (b'Z' | b'B' | b'C' | b'S' | b'I', Value::Int(x)) => i64::from(x),
        (b'J', Value::Long(x)) => x,
        (b'F', Value::Float(x)) => i64::from((x as f32).to_bits()),
        (b'D', Value::Float(x)) => x.to_bits() as i64,
        _ => {
            return Err(Fail::Refuse(
                "host returned a value of the wrong scalar type".into(),
            ));
        }
    })
}

fn dispatch<const N: usize>(
    backend: &mut Backend,
    handles: &super::handles::Handles,
    route: &Route,
    recv: jlong,
    args: [jlong; N],
    arrays: &[(usize, String, Vec<Value>)],
) -> Result<Value, Fail> {
    let receiver = match (route.kind, recv) {
        (RouteKind::Static | RouteKind::StaticField, 0) => None,
        (RouteKind::Static | RouteKind::StaticField, _) => {
            return Err(Fail::Refuse("static route has a receiver".into()));
        }
        (_, 0) => return Err(null_receiver()),
        (_, id) => Some(handle(handles, id)?),
    };
    let codes = &route.param_codes;
    if codes.len() != N {
        return Err(Fail::Refuse(
            "route arity does not match scalar entry point".into(),
        ));
    }
    if N == 1 && matches!(codes[0], b'L' | b'[') && args[0] != 0 {
        let arg = handle(handles, args[0])?;
        return backend.dispatch(route, receiver, std::slice::from_ref(arg), arrays);
    }
    let mut values: [Value; N] = std::array::from_fn(|_| Value::Void);
    for ((out, &ty), arg) in values.iter_mut().zip(codes).zip(args) {
        *out = value(handles, ty, arg)?;
    }
    backend.dispatch(route, receiver, &values, arrays)
}

/// Answer one scalar lane call. With a JNI environment, a route whose model keeps
/// an argument pins it afterwards; the FFM benchmark adapters pass none and measure
/// int and boolean routes, which keep nothing.
pub(super) fn invoke<const N: usize>(
    state: &mut State,
    mut env: Option<&mut JNIEnv>,
    id: jint,
    recv: jlong,
    args: [jlong; N],
) -> Result<jlong, Fail> {
    // A route linked since the model session was built binds now, before the
    // route is read.
    state.ensure_models_bound()?;
    // w1220 P5 re-check (R-P1-2): before any answer path.
    if let Some(route) = state.routes.get(id) {
        state.backend.note_hooked_route_entry(route);
        if super::entity_data::needs_boxed_route(&route.member) {
            let route = Arc::clone(route);
            return state.count_entity_call(&route.member);
        }
    }
    if let Some(route) = state.routes.get(id)
        && matches!(
            route.member.owner.as_str(),
            super::STYLE | super::TEXT_COLOR
        )
    {
        state.check_chat_route(id)?;
    }
    if state
        .routes
        .get(id)
        .is_some_and(|route| route.member.owner == super::FILE_TO_ID)
    {
        state.check_converter_route(id)?;
    }
    if N == 0
        && recv != 0
        && let Some(env) = env.as_deref_mut()
        && let Some(hash) = state.block_items.hash(env, state.route(id)?, recv)?
    {
        state.backend.host_calls += 1;
        return Ok(i64::from(hash));
    }
    if N == 0
        && recv != 0
        && !state.fabric_attachments.is_empty()
        && let Some(env) = env.as_deref_mut()
        && let Some(route) = state.routes.get(id)
        && state.attachment_call(id, route)
            == Some(super::fabric_attachment::AttachmentCall::IsPersistent)
    {
        let object = object_for_id(env, recv)?;
        if !object.is_null()
            && state.handles.get(recv).is_some()
            && let Some(present) = state.persistent_attachment(env, &object)?
        {
            return Ok(i64::from(present));
        }
    }
    // The tables are read while the backend answers; nothing is cloned on this path.
    let (answer, result_code, keeps, is_constructor) = {
        let State {
            routes,
            backend,
            handles,
            ..
        } = &mut *state;
        let route = routes
            .get(id)
            .ok_or_else(|| Fail::Refuse(format!("invalid route {id}")))?;
        if route.reference_result() {
            return Err(Fail::Refuse(
                "reference route through scalar result entry point".into(),
            ));
        }
        if route.has_array_param {
            // A Java array argument needs the whole state to be read.
            let route = Arc::clone(route);
            let arrays = match env.as_deref_mut() {
                Some(env) => state.lane_arrays(env, &route, args)?,
                None => Vec::new(),
            };
            let answer = dispatch(
                &mut state.backend,
                &state.handles,
                &route,
                recv,
                args,
                &arrays,
            )?;
            (answer, route.result_code, route.keeps, route.is_constructor)
        } else {
            let answer = dispatch(backend, handles, route, recv, args, &[])?;
            (answer, route.result_code, route.keeps, route.is_constructor)
        }
    };
    if is_constructor && let Some(route) = state.routes.get(id).cloned() {
        state.install_constructor(&route, recv, &answer)?;
    }
    if let Some(env) = env
        && keeps != Keeps::None
        && let Some(route) = state.routes.get(id)
    {
        let route = Arc::clone(route);
        state.keep_model_arguments(env, &route, recv, &args, &answer)?;
    }
    bits(result_code, answer)
}

macro_rules! lane {
    ($scalar:ident, $object:ident; $($arg:ident),*) => {
        extern "system" fn $scalar(mut env: JNIEnv, _class: JClass, id: jint, recv: jlong, $($arg: jlong),*) -> jlong {
            let watch = Watch::enter(&env, None);
            super::prelaunch_hold::touch(|| format!("bridge lane {id}"));
            hold_causes::crossing(Door::Lane, id);
            let answer = native_call(&mut env, 0, |s| s.member_text(id), |s, env| {
                invoke(s, Some(env), id, recv, [$($arg),*])
            });
            if let Some(watch) = watch {
                watch.finish(&env, None);
            }
            answer
        }

        extern "system" fn $object(mut env: JNIEnv, _class: JClass, id: jint, recv: jlong, $($arg: jlong),*) -> jobject {
            let watch = Watch::enter(&env, None);
            super::prelaunch_hold::touch(|| format!("bridge object lane {id}"));
            hold_causes::crossing(Door::ObjectLane, id);
            let answer = native_object(&mut env, |s| s.member_text(id), |s, env| {
                // Binds models, checks the route and notes it (w1220 P5 re-check, R-P1-2).
                let route = s.enter_object_lane(id)?;
                let args = [$($arg),*];
                if route.member.owner == super::FILE_TO_ID {
                    s.check_converter_route(id)?;
                    if route.member.name == "json" {
                        match args.as_slice() {
                            [0] => return Err(Fail::Refuse("missing file converter prefix".into())),
                            [arg] => match handle(&s.handles, *arg)? {
                                Value::Ref(Some(_)) => {}
                                Value::Ref(None) => {
                                    return Err(Fail::Refuse("missing file converter prefix".into()));
                                }
                                value => {
                                    if let Some(call) = super::placeholder_call(value) {
                                        return Err(Fail::Placeholder(call));
                                    }
                                    return Err(Fail::Refuse("wrong file converter prefix".into()));
                                }
                            },
                            _ => return Err(Fail::Refuse("wrong file converter prefix".into())),
                        }
                    }
                }
                if super::chat_values::is_chat_route(&route, &s.facts) {
                    s.check_lane_chat(env, id, &route, &args)?;
                }
                if let Some(call) = s.attachment_call(id, &route)
                    && let Some(answer) = call.lanes(s, env, &route, recv, &args)?
                {
                    return Ok(answer);
                }
                let captures = s.stream_captures(env, id, &route)?;
                let mut copied = false;
                let answer = if route.shape_union {
                    let &[first, rest] = args.as_slice() else {
                        return Err(Fail::Refuse("shape union expects two arguments".into()));
                    };
                    if recv != 0 {
                        return Err(Fail::Refuse("static route has a receiver".into()));
                    }
                    let first = value(&s.handles, b'L', first)?;
                    let array = object_for_id(env, rest)?;
                    if rest != 0 && array.is_null() {
                        return Err(Fail::Refuse("stale shape array handle".into()));
                    }
                    s.shape_union(env, &route, &first, array)?
                } else {
                    if route.brigadier_builder.is_some() {
                        // Brigadier's own builder needs the mod's objects, which only the
                        // boxed entry point hands over; a lane shim never routes here.
                        return Err(Fail::Refuse(
                            "Commands builder through a lane entry point".into(),
                        ));
                    }
                    if route.configure_spec {
                        let &[consumer_id] = args.as_slice() else {
                            return Err(Fail::Refuse("configure expects one consumer".into()));
                        };
                        if recv == 0 {
                            return Err(super::null_receiver());
                        }
                        if let Some(call) =
                            value(&s.handles, b'L', recv).ok().as_ref().and_then(super::placeholder_call)
                        {
                            return Err(Fail::Placeholder(call));
                        }
                        let builder = object_for_id(env, recv)?;
                        if builder.is_null() {
                            return Err(Fail::Refuse("stale ModConfigSpec$Builder handle".into()));
                        }
                        let consumer = if consumer_id == 0 {
                            jni::objects::JObject::null()
                        } else {
                            let obj = object_for_id(env, consumer_id)?;
                            if obj.is_null() {
                                return Err(Fail::Refuse("stale consumer handle".into()));
                            }
                            obj
                        };
                        return Ok(Produced::ConfigureSpec(super::ConfigureSpec::new(
                            builder, consumer,
                        )));
                    }
                    if super::weighted_method(&route) {
                        if args.len() != route.params.len() || (route.kind == RouteKind::Static && recv != 0) {
                            return Err(Fail::Refuse("invalid weighted list operands".into()));
                        }
                        let receiver = if recv == 0 {
                            jni::objects::JObject::null()
                        } else {
                            handle(&s.handles, recv)?;
                            object_for_id(env, recv)?
                        };
                        let operand = match args.as_slice() {
                            [input] if *input != 0 => {
                                handle(&s.handles, *input)?;
                                Some(object_for_id(env, *input)?)
                            }
                            [_] => Some(jni::objects::JObject::null()),
                            _ => None,
                        };
                        if let Some(result) = s.counted_weighted(env, id, &route, &receiver, operand)? {
                            return Ok(result);
                        }
                    }
                    if route.dfu_static_codec {
                        if recv != 0 {
                            return Err(Fail::Refuse("static field route has a receiver".into()));
                        }
                        let key = (route.member.owner.clone(), route.member.name.clone());
                        if let Some(cached) = s.dfu_static_codecs.get(&key) {
                            return Ok(Produced::GlobalObject(env.new_local_ref(cached.as_obj())?));
                        }
                        if s.is_dfu_codec_available(env, &key.0, &key.1)? {
                            return Ok(Produced::DfuStaticCodec {
                                owner: key.0,
                                name: key.1,
                            });
                        }
                    }
                    if let Some(dfu_call) = route.dfu_codec_call {
                        if route.kind == RouteKind::Static && recv != 0 {
                            return Err(Fail::Refuse("static route has a receiver".into()));
                        }
                        let receiver = s.handles.get(recv).cloned();
                        if s.dfu_receiver_matches(dfu_call, receiver.as_ref())
                            && s.is_dfu_factory_available(env, dfu_call.factory_name())? {
                            let mut op = s.prepare_dfu_call_lane(env, dfu_call, &route, recv, &args)?;
                            if op.compressed_inputs(s, env, recv != 0, &route)? && op.supports_inputs(env)? {
                                return Ok(Produced::DfuCodecCall(op));
                            }
                        }
                    }
                    if route.imc_read {
                        // The arguments arrive as handles; an IMC read needs
                        // their values to find the queue and the predicate.
                        let mut values = Vec::with_capacity(args.len());
                        for (&ty, &raw) in route.param_codes.iter().zip(args.iter()) {
                            values.push(value(&s.handles, ty, raw)?);
                        }
                        if let Some(read) = s.imc_read(env, &route, &values)? {
                            return Ok(Produced::Imc(read));
                        }
                    }
                    if s.enum_factory(id, &route) && recv == 0
                        && let &[raw] = args.as_slice()
                        && matches!(s.handles.get(raw), Some(Value::Host(h)) if h.kind() == crate::runtime::HostKind::Callback)
                    {
                        let supplier = object_for_id(env, raw)?;
                        return Ok(Produced::FromEnum(s.enum_carrier()?, Arc::clone(&route.result), supplier));
                    }
                    if s.root_walk == super::root_stream::Walk::Issued && super::root_stream::provider(&route)
                        && args.len()==route.params.len() {
                        let receiver = if recv==0 { jni::objects::JObject::null() } else {object_for_id(env,recv)?};
                        let arg=match args.as_slice(){ [id] if *id!=0=>object_for_id(env,*id)?, _=>jni::objects::JObject::null() };
                        if let Some(answer)=s.root_lookup(env,&route,&receiver,arg)? {return Ok(answer);}
                    }
                    if s.root_walk != super::root_stream::Walk::Unknown && super::root_stream::candidate(&route) {
                        let target = if route.simple_registry_insertion() { args.first().copied().unwrap_or_default() } else { recv };
                        let receiver = if target == 0 { None } else { Some(handle(&s.handles,target)?.clone()) };
                        if let Some(stream) = s.root_route(env,&route,receiver.as_ref(),args.len())? {
                            return Ok(stream);
                        }
                    }
                    if super::registry_views::candidate(&route) && recv != 0 && args.len() == route.params.len() {
                        let registry = handle(&s.handles, recv)?.clone();
                        let argument = match args.as_slice() {
                            &[id] => Some(value(&s.handles, b'L', id)?),
                            _ => None,
                        };
                        if let Some(view) = s.registry_view(env, &route, Some(&registry), argument.as_ref())? {
                            return Ok(view);
                        }
                    }
                    if super::empty_stack::candidate(&route) && recv == 0
                        && let Some(answer) = s.empty_stack_field(env, &route)?
                    {
                        return Ok(answer);
                    }
                    if super::particles::candidate(&route) && recv == 0 && args.len() == route.params.len() {
                        let mut values = Vec::with_capacity(args.len());
                        for (&ty, &raw) in route.param_codes.iter().zip(args.iter()) {
                            values.push(value(&s.handles, ty, raw)?);
                        }
                        if let Some(particle) = s.fabric_particle(&route, &values) {
                            return Ok(particle);
                        }
                    }
                    if super::block_entities::constructor(&route) && s.registry_initialization == Some(true)
                        && s.supports_transfer_api() {
                        s.require_initialized("net/minecraft/core/Holder$Reference")?;
                    }
                    if super::registration_effects::registration_route(&route) {
                        let mut inputs = Vec::with_capacity(args.len());
                        for (&code, &raw) in route.param_codes.iter().zip(&args) {
                            inputs.push(value(&s.handles, code, raw)?);
                        }
                        let receiver = if recv == 0 { None } else { Some(handle(&s.handles, recv)?.clone()) };
                        s.refuse_string_value(env, &route, receiver.as_ref(), &inputs, |env, index| {
                            object_for_id(env, args[index])
                        })?;
                    }
                    let arrays = s.lane_arrays(env, &route, args)?;
                    let answer = if route.member.owner == super::COMPONENT_BUILDER && route.member.name == "persistent"
                        && recv != 0 && let &[id] = args.as_slice()
                        && let builder = value(&s.handles, b'L', recv)?
                        && let Some(codec) = s.captured_component_codec(env, &route, &builder, &value(&s.handles, b'L', id)?)?
                    {
                        s.backend.dispatch(&route, Some(&builder), &[codec], &arrays)?
                    } else if route.simple_registry_factory() && recv == 0
                        && let &[key, loader] = args.as_slice()
                        && let Some(value) = s.register_simple(env, &[
                            value(&s.handles, b'L', key)?, value(&s.handles, b'L', loader)?
                        ])?
                    {
                        value
                    } else if let Some(captures) = &captures && captures.uses_components(s)
                        && recv == 0 && route.kind == RouteKind::Static && args.len() == route.params.len()
                    {
                        let mut inputs = Vec::with_capacity(args.len());
                        for (&code, &raw) in route.param_codes.iter().zip(&args) {
                            inputs.push(value(&s.handles, code, raw)?);
                        }
                        captures.copy_lanes(env, recv, &args)?;
                        copied = true;
                        captures.components(s, env, &mut inputs)?;
                        s.backend.dispatch(&route, None, &inputs, &arrays)?
                    } else {
                        dispatch(&mut s.backend, &s.handles, &route, recv, args, &arrays)?
                    };
                    if super::registration_effects::registration_route(&route) {
                        let mut inputs = Vec::with_capacity(args.len());
                        for (&code, &raw) in route.param_codes.iter().zip(&args) {
                            inputs.push(value(&s.handles, code, raw)?);
                        }
                        let receiver = if recv == 0 { None } else { Some(handle(&s.handles, recv)?.clone()) };
                        if let Some(registration) = s.retain_registration(env, &route, receiver.as_ref(), &inputs, Some(&args), &answer)? {
                            return Ok(Produced::Registration(registration, answer));
                        }
                    }
                    if route.member.name == "buildAndRegister" && let [id] = args.as_slice() {
                        s.retain_rule_id(env, *id, &answer)?;
                    }
                    if super::block_entities::constructor(&route)
                        && let &[factory, blocks] = args.as_slice()
                        && recv != 0 && factory != 0 && blocks != 0
                    {
                        let product = value(&s.handles, b'L', recv)?;
                        let receiver = object_for_id(env, recv)?;
                        let factory = object_for_id(env, factory)?;
                        let blocks = object_for_id(env, blocks)?;
                        s.block_entity_fields(env, &product, &receiver, &factory, &blocks)?;
                    }
                    if route.simple_registry_insertion() {
                        s.pin_simple_entry(env, &args, &answer)?;
                    }
                    // As on the boxed path: a loader metadata/origin or game-model answer with no
                    // exact shim class crosses as a counted placeholder.
                    let answer = s.count_unshimmed_loader(&route, answer)?;
                    let leaf = s.stream_leaf(id, &answer);
                    let answer = s.downgrade_unshimmed_answer(env, &route, answer)?;
                    if let Some(leaf) = leaf && super::placeholder_call(&answer).is_some() {
                        return Ok(Produced::StreamLeaf(answer, Arc::clone(&route.result), leaf, id));
                    }
                    if route.is_constructor {
                        s.install_constructor(&route, recv, &answer)?;
                    }
                    if route.keeps != Keeps::None {
                        s.keep_model_arguments(env, &route, recv, &args, &answer)?;
                    }
                    answer
                };
                if let Some(captures) = captures && captures.accepts(&answer) {
                    if !copied {
                        captures.copy_lanes(env, recv, &args)?;
                    }
                    return Ok(Produced::StreamCodec(answer, Arc::clone(&route.result), captures));
                }
                if matches!(route.member.name.as_str(), "uniformFields" | "commonFields" | "settingsCodec") && recv == 0
                    && let [instance] = args.as_slice()
                    && let Some(result) = s.counted_record_fields(env, &route, *instance, &answer)?
                {
                    return Ok(result);
                }
                if route.member.name == "createIndexLookup" && recv == 0
                    && let [list] = args.as_slice()
                    && s.deferred_lookup_source(env, id, &route, &answer, *list)?
                {
                    return Ok(Produced::CountedEnumLookup(answer, s.session_id));
                }
                if route.member.owner == super::FILE_TO_ID {
                    if super::file_to_id::factory(&route, &answer) {
                        let &[argument] = args.as_slice() else {
                            return Err(Fail::Refuse("missing file converter argument".into()));
                        };
                        let prefix = object_for_id(env, argument)?;
                        return Ok(Produced::JsonConverter(answer, prefix, s.session_id));
                    }
                    if let Some(result) = s.converter_read(env, &route, s.handles.get(recv), &answer)? {
                        return Ok(result);
                    }
                }
                if let &[_, fallback] = args.as_slice()
                    && let Some(value) = s.handles.get(fallback)
                    && super::empty_stack::answered_boxed_fallback(
                        &route,
                        s.handles.get(recv),
                        value,
                        &answer,
                    )
                {
                    let original = object_for_id(env, fallback)?;
                    if original.is_null() {
                        return Err(Fail::Refuse("collected handle".into()));
                    }
                    return Ok(Produced::GlobalObject(original));
                }
                // The receiver arrives as its handle ID (0 for a static field).
                Ok(super::produced(s, &route, id, Some(recv), answer))
            });
            if let Some(watch) = watch {
                watch.finish(&env, Some(answer.is_null()));
            }
            answer
        }
    }
}

lane!(invoke0, object0;);
lane!(invoke1, object1; a);
lane!(invoke2, object2; a, b);
lane!(invoke3, object3; a, b, c);

pub(super) fn natives() -> [NativeMethod; 8] {
    [
        super::native("invoke0", "(IJ)J", invoke0 as *mut c_void),
        super::native("invoke1", "(IJJ)J", invoke1 as *mut c_void),
        super::native("invoke2", "(IJJJ)J", invoke2 as *mut c_void),
        super::native("invoke3", "(IJJJJ)J", invoke3 as *mut c_void),
        super::native("object0", "(IJ)Ljava/lang/Object;", object0 as *mut c_void),
        super::native("object1", "(IJJ)Ljava/lang/Object;", object1 as *mut c_void),
        super::native(
            "object2",
            "(IJJJ)Ljava/lang/Object;",
            object2 as *mut c_void,
        ),
        super::native(
            "object3",
            "(IJJJJ)Ljava/lang/Object;",
            object3 as *mut c_void,
        ),
    ]
}

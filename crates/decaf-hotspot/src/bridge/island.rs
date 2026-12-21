//! Wave 1220 I2: shape calls answered by the game-class island.
//!
//! `horizon_native_java`'s `voxel_shape_gate::shape_route` decides, once per call, whether a
//! shape call is answered by the host's models (`Model`), by the island (`Island`) or counted
//! (`Count`). Only the bridge can take the island route, because the island is Java: the island
//! loader's own copy of the game's shape classes with the selected Mixins woven in
//! (`decaf.rt.island`, `docs/hotspot/island.md`). This module is that door:
//!
//! * [`State::island_answer`] runs before the host dispatch (the boxed path in `boxed_answer`,
//!   both lane paths in `lanes.rs`). For a call the route sends to the island it converts the
//!   operands ([`horizon_native_java::island_arg`]), calls `decaf.rt.island.IslandCalls.call`,
//!   and converts the answer back. Any other route returns `None` and the call goes on to the
//!   host, whose dispatch counts a `Count` route (and an `Island` route, should one arrive
//!   there).
//! * [`State::island_boxes`] answers `VoxelShape.forAllBoxes` on an island shape: the island
//!   collects the boxes, and the bridge hands them to the mod's consumer exactly as P9 does for
//!   a host shape (`voxel_shapes::Call`).
//! * [`State::island_union`] answers the varargs `Shapes.or(VoxelShape, VoxelShape...)`, whose
//!   array only `State::shape_union` can read: the route is asked with the array's elements as
//!   operands, and the island makes its own `VoxelShape[]` of them.
//!
//! **Values across the loaders.** An island object reaches the mod as a host handle of kind
//! `IslandObject` (`fam|slot`, the slot interned by identity in `IslandCalls`, so singletons
//! keep their identity); its `getClass` counts and `instanceof` answers only for the family's
//! declared supertypes. An exact `AABB`, the vanilla `Direction` enums and `BooleanOp`'s
//! constants convert both ways; a host `VoxelShape`, a string, a mod object or any other value
//! never enters the island (the route counts the call first). An array crosses only for the
//! varargs `Shapes.or`, one element at a time by the same rules, and only while the woven body
//! does nothing with it but read its elements (`Island.arrayEntries`): the island's array is a
//! copy, so a body that kept it or wrote to it would do that to the wrong one. Only answers the
//! island returned in one of those forms are converted; anything else counts.
//!
//! **Failures count, never fall back.** An island abort (an edge, a slice stub, a link error,
//! an exception, an abort a Mixin handler swallowed) comes back as `COUNTED`, and the call is
//! recorded as an unknown host call, as P9 records a closed varargs join. No
//! island failure is ever answered by the host's model.
//!
//! **The report.** `Bridge.islandReport` (below) records the island's status, key, classes and
//! open entries in the host once, before any entrypoint; without it every blocked shape call
//! counts, as on the base. A launch that declares the player's game jar builds the island, or
//! takes the one an earlier launch stored (`loader::island`, `LaunchIsland`), and then reports it.

use super::*;
use horizon_native_java::{
    IslandArg, IslandReport, IslandStatus, ShapeRoute, island_aabb, island_arg, island_call_owner,
    island_constant, island_object, island_slot,
};
use std::collections::BTreeSet;

const ISLAND_CALLS: &str = "decaf/rt/island/IslandCalls";
const VOXEL_SHAPE: &str = "net/minecraft/world/phys/shapes/VoxelShape";
const FOR_ALL_BOXES: &str = "(Lnet/minecraft/world/phys/shapes/Shapes$DoubleLineConsumer;)V";

/// `IslandCalls`' result tags and call kinds.
const VALUE: i32 = 0;
const OBJECT: i32 = 1;
const AABB: i32 = 2;
const CONSTANT: i32 = 3;
const KIND_STATIC: i32 = 0;
const KIND_VIRTUAL: i32 = 1;
const KIND_STATIC_FIELD: i32 = 3;

/// Whether a report that may answer has been recorded in this process: a cheap precheck so the
/// lane fast path decodes nothing when no island can answer (always, until a launch builds one).
/// The decision itself is always `shape_route`'s, over the host's own report.
static ISLAND_ANSWERS: AtomicBool = AtomicBool::new(false);

/// Whether any island report that may answer was recorded (the lanes' precheck).
pub(super) fn may_answer() -> bool {
    ISLAND_ANSWERS.load(Ordering::Acquire)
}

impl State {
    /// The island's answer to `route` with these operands when the shape route is
    /// [`ShapeRoute::Island`]; `None` for any other route (the host dispatch handles it). A call
    /// the island cannot answer is counted here: `Err(Fail::Counted)`.
    pub(super) fn island_answer(
        &mut self,
        env: &mut JNIEnv,
        route: &Route,
        receiver: Option<&Value>,
        args: &[Value],
    ) -> Result<Option<Value>, Fail> {
        if !may_answer() || route.is_constructor {
            return Ok(None);
        }
        let r = &route.member;
        if self.backend.model_context().shape_route(r, receiver, args) != ShapeRoute::Island {
            return Ok(None);
        }
        let kind = match route.kind {
            RouteKind::Static => KIND_STATIC,
            RouteKind::Virtual => KIND_VIRTUAL,
            RouteKind::StaticField => KIND_STATIC_FIELD,
            RouteKind::InstanceField => return self.island_counted(r).map(Some),
        };
        if r.owner == VOXEL_SHAPE && r.name == "forAllBoxes" {
            // The consumer is the mod's: only `island_boxes` (boxed path) may run it.
            return self.island_counted(r).map(Some);
        }
        let receiver_slot = match receiver {
            None => -1,
            Some(v) => match island_slot(v) {
                Some(slot) => slot,
                None => return self.island_counted(r).map(Some),
            },
        };
        let operands = match island_operands(route, args) {
            Some(operands) => operands,
            None => return self.island_counted(r).map(Some),
        };
        self.backend.host_calls += 1;
        match call_island(
            env,
            island_call_owner(r),
            r,
            kind,
            receiver_slot,
            &operands,
            &route.result,
        )? {
            Some(value) => Ok(Some(value)),
            None => self.island_counted(r).map(Some),
        }
    }

    /// `VoxelShape.forAllBoxes(consumer)` on an island shape: the boxes the island's own
    /// `forAllBoxes` gave, for the mod's consumer (run with the state released). `None` when the
    /// route is not the island's; counted when the island cannot answer or the consumer is null
    /// (the real loop throws only once a box exists).
    pub(super) fn island_boxes<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        route: &Route,
        receiver: Option<&Value>,
        args: Option<&JObjectArray>,
    ) -> Result<Option<Produced<'l>>, Fail> {
        let r = &route.member;
        if !may_answer()
            || r.owner != VOXEL_SHAPE
            || r.name != "forAllBoxes"
            || r.descriptor != FOR_ALL_BOXES
            || route.kind != RouteKind::Virtual
        {
            return Ok(None);
        }
        let Some(shape) = receiver.filter(|v| island_slot(v).is_some()) else {
            return Ok(None);
        };
        let Some(args) = args.filter(|a| !a.is_null()) else {
            return self.island_counted(r).map(|_| None);
        };
        if env.get_array_length(args)? != 1 {
            return Err(Fail::Refuse("forAllBoxes expects one argument".into()));
        }
        let consumer = env.get_object_array_element(args, 0)?;
        // The consumer is the mod's own object, never an island operand: the route is decided
        // on the receiver alone, as `shape_boxes` decides it for a host shape.
        if consumer.is_null()
            || self
                .backend
                .model_context()
                .shape_route(r, Some(shape), &[])
                != ShapeRoute::Island
        {
            return self.island_counted(r).map(|_| None);
        }
        let slot = island_slot(shape).unwrap_or(-1);
        self.backend.host_calls += 1;
        let flat = call_static_object(env, "boxes", "(I)[D", &[JValue::Int(slot)])?;
        if flat.is_null() {
            return self.island_counted(r).map(|_| None);
        }
        let flat = JDoubleArray::from(flat);
        let len = env.get_array_length(&flat)? as usize;
        if !len.is_multiple_of(6) {
            return self.island_counted(r).map(|_| None);
        }
        let mut doubles = vec![0.0; len];
        env.get_double_array_region(&flat, 0, &mut doubles)?;
        let boxes = doubles.as_chunks::<6>().0.to_vec();
        Ok(Some(Produced::VoxelShape(voxel_shapes::Call::new(
            consumer, boxes,
        ))))
    }

    /// The varargs join `Shapes.or(first, rest...)` when the host's shape answers are closed for
    /// it: the island's own join when the route with every element as an operand is
    /// [`ShapeRoute::Island`]. Anything else counts: a null array (the real call throws), and one
    /// element that is no island operand (a host shape, a mod's own shape, a placeholder) counts
    /// the whole call. A null element goes to the island, whose real body throws or answers.
    pub(super) fn island_union(
        &mut self,
        env: &mut JNIEnv,
        route: &Route,
        first: &Value,
        rest: Option<&[Value]>,
    ) -> Result<Value, Fail> {
        let r = &route.member;
        let Some(rest) = rest.filter(|_| may_answer()) else {
            return self.island_counted(r);
        };
        let operands: Vec<Value> = std::iter::once(first).chain(rest).cloned().collect();
        if self.backend.model_context().shape_route(r, None, &operands) != ShapeRoute::Island {
            return self.island_counted(r);
        }
        let Some(operands) = union_operands(first, rest) else {
            return self.island_counted(r);
        };
        self.backend.host_calls += 1;
        match call_island(
            env,
            island_call_owner(r),
            r,
            KIND_STATIC,
            -1,
            &operands,
            &route.result,
        )? {
            Some(value) => Ok(value),
            None => self.island_counted(r),
        }
    }

    /// Records island call `r` as an unknown host call and fails it as counted.
    fn island_counted(&mut self, r: &MethodRef) -> Result<Value, Fail> {
        self.backend.host_calls += 1;
        self.backend
            .model_context()
            .record_unknown_host_call(r)
            .map_err(native_fail)?;
        Err(Fail::Counted)
    }

    /// `Bridge.islandReport`: records the launch island's report in the host, once.
    fn record_island_report(&mut self, report: IslandReport) -> bool {
        let answers = report.answers();
        let recorded = self.backend.model_context().set_island_report(report);
        if recorded && answers {
            ISLAND_ANSWERS.store(true, Ordering::Release);
        }
        recorded
    }
}

/// The island forms of `args`, each matched against its parameter's kind (a primitive takes a
/// number, a reference takes null, a slot, an `AABB` or a constant); `None` when any has none or
/// a parameter is an array (only [`State::island_union`] reads one).
fn island_operands(route: &Route, args: &[Value]) -> Option<Vec<IslandArg>> {
    if args.len() != route.params.len() {
        return None;
    }
    route
        .params
        .iter()
        .zip(args)
        .map(|(param, value)| {
            let arg = island_arg(value)?;
            let primitive = matches!(
                param.as_bytes().first(),
                Some(b'Z' | b'B' | b'C' | b'S' | b'I' | b'J' | b'F' | b'D')
            );
            let fits = match &arg {
                IslandArg::Int(_) => primitive && !matches!(param.as_str(), "J" | "F" | "D"),
                IslandArg::Long(_) => param == "J",
                IslandArg::Double(_) => matches!(param.as_str(), "F" | "D"),
                IslandArg::Null
                | IslandArg::Slot(_)
                | IslandArg::Aabb(_)
                | IslandArg::Constant(_) => param.starts_with('L'),
                IslandArg::Array(_) => false,
            };
            fits.then_some(arg)
        })
        .collect()
}

/// The two operands of a varargs join: the first shape, and the array as its elements' island
/// forms. `None` when one of them is no island object or null.
fn union_operands(first: &Value, rest: &[Value]) -> Option<Vec<IslandArg>> {
    let shape = |value: &Value| {
        island_arg(value).filter(|arg| matches!(arg, IslandArg::Null | IslandArg::Slot(_)))
    };
    let rest = rest.iter().map(shape).collect::<Option<Vec<_>>>()?;
    Some(vec![shape(first)?, IslandArg::Array(rest)])
}

/// `operands` as `IslandCalls.call` takes them: an `Object[]` with one object per operand (an
/// array operand is an `Object[]` of its elements, made the same way).
fn operand_array<'l>(
    env: &mut JNIEnv<'l>,
    operands: &[IslandArg],
) -> Result<JObjectArray<'l>, Fail> {
    let array = env.new_object_array(operands.len() as i32, "java/lang/Object", JObject::null())?;
    for (i, arg) in operands.iter().enumerate() {
        let element = match arg {
            IslandArg::Int(v) => env.new_object("java/lang/Integer", "(I)V", &[JValue::Int(*v)])?,
            IslandArg::Long(v) => env.new_object("java/lang/Long", "(J)V", &[JValue::Long(*v)])?,
            IslandArg::Double(v) => {
                env.new_object("java/lang/Double", "(D)V", &[JValue::Double(*v)])?
            }
            IslandArg::Null => JObject::null(),
            IslandArg::Slot(slot) => {
                env.new_object("java/lang/Integer", "(I)V", &[JValue::Int(*slot)])?
            }
            IslandArg::Aabb(fields) => {
                let doubles = env.new_double_array(6)?;
                env.set_double_array_region(&doubles, 0, &fields[..])?;
                JObject::from(doubles)
            }
            IslandArg::Constant(text) => JObject::from(env.new_string(text)?),
            IslandArg::Array(elements) => JObject::from(operand_array(env, elements)?),
        };
        env.set_object_array_element(&array, i as i32, &element)?;
        // A mod's array may be long: keep one local reference per element at a time.
        env.delete_local_ref(element)?;
    }
    Ok(array)
}

/// One `IslandCalls.call`; `None` when the island counted it or answered in a form the host has
/// no exact value for.
fn call_island(
    env: &mut JNIEnv,
    owner: &str,
    r: &MethodRef,
    kind: i32,
    receiver: i32,
    operands: &[IslandArg],
    result: &str,
) -> Result<Option<Value>, Fail> {
    let array = operand_array(env, operands)?;
    let owner = env.new_string(owner)?;
    let name = env.new_string(&r.name)?;
    let desc = env.new_string(&r.descriptor)?;
    let out = call_static_object(
        env,
        "call",
        "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;II[Ljava/lang/Object;)[Ljava/lang/Object;",
        &[
            JValue::from(&owner),
            JValue::from(&name),
            JValue::from(&desc),
            JValue::Int(kind),
            JValue::Int(receiver),
            JValue::from(&array),
        ],
    )?;
    if out.is_null() {
        return Ok(None);
    }
    let out = JObjectArray::from(out);
    let tag = env.get_object_array_element(&out, 0)?;
    let tag = env.call_method(&tag, "intValue", "()I", &[])?.i()?;
    let payload = env.get_object_array_element(&out, 1)?;
    Ok(match tag {
        VALUE => plain_value(env, &payload, result)?,
        OBJECT => {
            let slot = env.call_method(&payload, "intValue", "()I", &[])?.i()?;
            let family = env.get_object_array_element(&out, 2)?;
            let family: String = env.get_string(&JString::from(family))?.into();
            result
                .starts_with('L')
                .then(|| island_object(&family, slot))
        }
        AABB => {
            let doubles = JDoubleArray::from(payload);
            if env.get_array_length(&doubles)? != 6 || !result.starts_with('L') {
                return Ok(None);
            }
            let mut fields = [0.0; 6];
            env.get_double_array_region(&doubles, 0, &mut fields)?;
            Some(island_aabb(fields))
        }
        CONSTANT => {
            let text: String = env.get_string(&JString::from(payload))?.into();
            text.split_once('|')
                .filter(|_| result.starts_with('L'))
                .and_then(|(owner, name)| island_constant(owner, name))
        }
        _ => None,
    })
}

/// A primitive (or void, or null) answer of declared type `result`; `None` for any other.
fn plain_value(env: &mut JNIEnv, payload: &JObject, result: &str) -> Result<Option<Value>, Fail> {
    if result == "V" {
        return Ok(Some(Value::Void));
    }
    if payload.is_null() {
        return Ok(result.starts_with('L').then_some(Value::Ref(None)));
    }
    Ok(match result {
        "Z" if is_box(env, payload, "java/lang/Boolean")? => Some(Value::Int(i32::from(
            env.call_method(payload, "booleanValue", "()Z", &[])?.z()?,
        ))),
        "C" if is_box(env, payload, "java/lang/Character")? => Some(Value::Int(i32::from(
            env.call_method(payload, "charValue", "()C", &[])?.c()?,
        ))),
        "B" | "S" | "I" if is_box(env, payload, "java/lang/Number")? => Some(Value::Int(
            env.call_method(payload, "intValue", "()I", &[])?.i()?,
        )),
        "J" if is_box(env, payload, "java/lang/Long")? => Some(Value::Long(
            env.call_method(payload, "longValue", "()J", &[])?.j()?,
        )),
        "F" if is_box(env, payload, "java/lang/Float")? => Some(Value::Float(f64::from(
            env.call_method(payload, "floatValue", "()F", &[])?.f()?,
        ))),
        "D" if is_box(env, payload, "java/lang/Double")? => Some(Value::Float(
            env.call_method(payload, "doubleValue", "()D", &[])?.d()?,
        )),
        // A string, a box for a reference type or any other object has no exact host form here.
        _ => None,
    })
}

/// Whether `payload` is an instance of `class`.
fn is_box(env: &mut JNIEnv, payload: &JObject, class: &str) -> Result<bool, Fail> {
    Ok(env.is_instance_of(payload, class)?)
}

/// `IslandCalls.<name>` returning an object. A throwable escaping it (only class loading can:
/// `IslandCalls` catches everything else) is cleared and gives `null`, which counts.
fn call_static_object<'l>(
    env: &mut JNIEnv<'l>,
    name: &str,
    sig: &str,
    args: &[JValue],
) -> Result<JObject<'l>, Fail> {
    match env.call_static_method(ISLAND_CALLS, name, sig, args) {
        Ok(v) => Ok(v.l()?),
        Err(_) => {
            if env.exception_check()? {
                env.exception_clear()?;
            }
            Ok(JObject::null())
        }
    }
}

/// `Bridge.islandReport(status, key, classes, openEntries)`: the launch island's report, once,
/// from `decaf.rt.island.IslandCalls.publish` after `Island.build` and before any entrypoint.
/// Returns whether it was recorded (a second report, or one with an unknown status, is not).
pub(super) extern "system" fn island_report<'l>(
    mut env: JNIEnv<'l>,
    _c: JClass<'l>,
    status: JString<'l>,
    key: JString<'l>,
    classes: JObjectArray<'l>,
    open: JObjectArray<'l>,
) -> jboolean {
    native_call(
        &mut env,
        0,
        |_| "decaf/rt/Bridge#islandReport".into(),
        |s, env| {
            let status: String = env.get_string(&status)?.into();
            let status = match status.as_str() {
                "OPEN" => IslandStatus::Open,
                "PARTIAL" => IslandStatus::Partial,
                "CLOSED" => IslandStatus::Closed,
                _ => return Ok(0),
            };
            let key: String = env.get_string(&key)?.into();
            let report = IslandReport {
                status,
                key,
                classes: strings(env, &classes)?,
                open_entries: strings(env, &open)?,
            };
            Ok(jboolean::from(s.record_island_report(report)))
        },
    )
}

/// `Bridge.islandSelection(String[] classes)`: the Mixins the host knows real Mixin selected for
/// each class (binary names), as `Island.Declared.selection` takes them. One row per class,
/// `class` then a tab then the Mixins (binary names) joined by commas, in the order given; a `?`
/// after a Mixin whose config plugin's decision is not known. From `HostContext::mixin_selection`,
/// so linked jars and the plugins' real decisions are in: the launch hands those over
/// (`Counted.decided`) before `LaunchIsland.build` asks. Null before that, or when selection
/// failed: the island then closes. Asked for the island's own classes, whose applied Mixins must
/// be these, and for the other classes a stored island's proof read (`Selections.watched`).
pub(super) extern "system" fn island_selection<'l>(
    mut env: JNIEnv<'l>,
    _c: JClass<'l>,
    classes: JObjectArray<'l>,
) -> jobject {
    native_call(
        &mut env,
        std::ptr::null_mut(),
        |_| "decaf/rt/Bridge#islandSelection".into(),
        |s, env| {
            let mut rows = Vec::new();
            for class in ordered_strings(env, &classes)? {
                let internal = class.replace('.', "/");
                let Some(selected) = s.backend.model_context().mixin_selection(&internal) else {
                    return Ok(std::ptr::null_mut());
                };
                let mixins: Vec<String> = selected
                    .iter()
                    .map(|m| m.name.replace('/', ".") + if m.certain { "" } else { "?" })
                    .collect();
                rows.push(format!("{class}\t{}", mixins.join(",")));
            }
            let out =
                env.new_object_array(rows.len() as i32, "java/lang/String", JObject::null())?;
            for (i, row) in rows.iter().enumerate() {
                let row = env.new_string(row)?;
                env.set_object_array_element(&out, i as i32, row)?;
            }
            Ok(out.into_raw())
        },
    )
}

/// `Bridge.fileSha256s(String[] paths)`: `loader::island::file_sha256s`, one lowercase hex digest
/// per path in the order given, null where the file cannot be read. Null when a path is null.
pub(super) extern "system" fn file_sha256s<'l>(
    mut env: JNIEnv<'l>,
    _c: JClass<'l>,
    paths: JObjectArray<'l>,
) -> jobject {
    native_call(
        &mut env,
        std::ptr::null_mut(),
        |_| "decaf/rt/Bridge#fileSha256s".into(),
        |_, env| {
            let list = ordered_strings(env, &paths)?;
            if paths.is_null() || env.get_array_length(&paths)? as usize != list.len() {
                return Ok(std::ptr::null_mut());
            }
            let digests = crate::loader::island::file_sha256s(&list);
            let out =
                env.new_object_array(digests.len() as i32, "java/lang/String", JObject::null())?;
            for (i, digest) in digests.iter().enumerate() {
                if let Some(digest) = digest {
                    let digest = env.new_string(digest)?;
                    env.set_object_array_element(&out, i as i32, digest)?;
                }
            }
            Ok(out.into_raw())
        },
    )
}

/// The strings of `array` in order (nulls skipped).
fn ordered_strings(env: &mut JNIEnv, array: &JObjectArray) -> Result<Vec<String>, Fail> {
    let mut out = Vec::new();
    if array.is_null() {
        return Ok(out);
    }
    for i in 0..env.get_array_length(array)? {
        let element = env.get_object_array_element(array, i)?;
        if !element.is_null() {
            out.push(env.get_string(&JString::from(element))?.into());
        }
    }
    Ok(out)
}

fn strings(env: &mut JNIEnv, array: &JObjectArray) -> Result<BTreeSet<String>, Fail> {
    let mut out = BTreeSet::new();
    if array.is_null() {
        return Ok(out);
    }
    for i in 0..env.get_array_length(array)? {
        let element = env.get_object_array_element(array, i)?;
        if !element.is_null() {
            out.insert(env.get_string(&JString::from(element))?.into());
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use horizon_native_java::island_object;

    /// The varargs join's operands: the array element by element, island objects and nulls only.
    #[test]
    fn union_operands_convert_each_element() {
        let shape = |slot| island_object("vs", slot);
        let null = Value::Ref(None);
        assert_eq!(
            union_operands(&shape(3), &[]),
            Some(vec![IslandArg::Slot(3), IslandArg::Array(vec![])])
        );
        assert_eq!(
            union_operands(&shape(3), &[shape(0), null.clone(), shape(7)]),
            Some(vec![
                IslandArg::Slot(3),
                IslandArg::Array(vec![
                    IslandArg::Slot(0),
                    IslandArg::Null,
                    IslandArg::Slot(7)
                ])
            ])
        );
        // One element that is no shape of the island's counts the whole call.
        for other in [
            Value::Ref(Some("jar/demo/MyShape#1".into())),
            Value::Int(1),
            island_aabb([0.0, 0.0, 0.0, 1.0, 1.0, 1.0]),
        ] {
            assert_eq!(
                union_operands(&shape(3), &[shape(0), other.clone()]),
                None,
                "{other:?} in the array"
            );
            assert_eq!(union_operands(&other, &[]), None, "{other:?} first");
        }
    }
}

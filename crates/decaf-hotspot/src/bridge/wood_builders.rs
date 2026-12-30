//! Set types and wood types a mod makes: Fabric API's `BlockSetTypeBuilder` and `WoodTypeBuilder`
//! (fabric-object-builder-api-v1 24.1.15) and the short constructors of 26.3's `BlockSetType` and
//! `WoodType` (`register` of both is counted by the generic `registers_block_type` path).
//!
//! javap: a builder is private fields with no class initializer; its constructor stores the
//! constants of [`DEFAULTS`], each setter stores its argument and returns `this`, `copyOf` is the
//! constructor and then every setter with the source's own components, `build` is the record's
//! canonical constructor on `id.toString()` and the fields, and `register` hands the built record
//! to the game's `register`. That one is `TYPES.put(type.name(), type)` and returns its argument.
//! `TYPES` is read by the two `CODEC`s and `values()`, which stay counted.
//!
//! So the objects are real ones that hold the mod's references. A builder or a record answers for
//! its fields only while its handle is marked complete (`Handles::mark_equipment`): one operand
//! the host does not know clears the mark, and the call is counted.
use super::block_records::{
    EVENT, Fields, PRESSURE, SET, SET_FIELDS, SOUND, WOOD, WOOD_FIELDS, constructor, descriptor,
};
use super::*;
use jni::objects::JValueOwned;

const SET_BUILDER: &str =
    "net/fabricmc/fabric/api/object/builder/v1/block/type/BlockSetTypeBuilder";
const WOOD_BUILDER: &str = "net/fabricmc/fabric/api/object/builder/v1/block/type/WoodTypeBuilder";
const EVENTS: &str = "net/minecraft/sounds/SoundEvents";
const IDENTIFIER: &str = "net/minecraft/resources/Identifier";

/// A builder's fields, which its setters are named after, with what its constructor and the
/// record's short constructor store: a boolean, or the constant of the type's own class
/// (`SoundEvents` for a sound event). In the order of the record's components after `name` (and
/// `setType`), which `build` passes them in.
type Defaults = &'static [(&'static str, &'static str, &'static str)];
const SET_DEFAULTS: Defaults = &[
    ("openableByHand", "Z", "true"),
    ("openableByWindCharge", "Z", "true"),
    ("buttonActivatedByArrows", "Z", "true"),
    ("pressurePlateActivationRule", PRESSURE, "EVERYTHING"),
    ("soundType", SOUND, "WOOD"),
    ("doorCloseSound", EVENT, "WOODEN_DOOR_CLOSE"),
    ("doorOpenSound", EVENT, "WOODEN_DOOR_OPEN"),
    ("trapdoorCloseSound", EVENT, "WOODEN_TRAPDOOR_CLOSE"),
    ("trapdoorOpenSound", EVENT, "WOODEN_TRAPDOOR_OPEN"),
    (
        "pressurePlateClickOffSound",
        EVENT,
        "WOODEN_PRESSURE_PLATE_CLICK_OFF",
    ),
    (
        "pressurePlateClickOnSound",
        EVENT,
        "WOODEN_PRESSURE_PLATE_CLICK_ON",
    ),
    ("buttonClickOffSound", EVENT, "WOODEN_BUTTON_CLICK_OFF"),
    ("buttonClickOnSound", EVENT, "WOODEN_BUTTON_CLICK_ON"),
];
const WOOD_DEFAULTS: Defaults = &[
    ("soundType", SOUND, "WOOD"),
    ("hangingSignSoundType", SOUND, "HANGING_SIGN"),
    ("fenceGateCloseSound", EVENT, "FENCE_GATE_CLOSE"),
    ("fenceGateOpenSound", EVENT, "FENCE_GATE_OPEN"),
];

/// One of the two families: the builder, its record and how the record's components start.
#[derive(Clone, Copy)]
pub(crate) struct Family {
    builder: &'static str,
    record: &'static str,
    defaults: Defaults,
    components: Fields,
}

impl Family {
    const SET: Self = Self {
        builder: SET_BUILDER,
        record: SET,
        defaults: SET_DEFAULTS,
        components: SET_FIELDS,
    };
    const WOOD: Self = Self {
        builder: WOOD_BUILDER,
        record: WOOD,
        defaults: WOOD_DEFAULTS,
        components: WOOD_FIELDS,
    };

    /// The components before the builder's fields: the name, and a wood type's set type.
    fn leading(self) -> Fields {
        &self.components[..self.components.len() - self.defaults.len()]
    }
}

/// The constants a builder's constructor stores, each through its ordinary static field route.
/// The caller holds no state lock.
fn defaults<'l>(env: &mut JNIEnv<'l>, family: Family) -> Result<Vec<JValueOwned<'l>>, Fail> {
    let mut values = Vec::with_capacity(family.defaults.len());
    for &(_, ty, constant) in family.defaults {
        let value = match ty {
            "Z" => JValueOwned::Bool(u8::from(constant == "true")),
            PRESSURE => env.get_static_field(ty, constant, descriptor(ty))?,
            _ => {
                let class = if ty == EVENT { EVENTS } else { ty };
                let getter = format!("$decaf$get${constant}");
                env.call_static_method(class, getter, format!("(){}", descriptor(ty)), &[])?
            }
        };
        values.push(value);
    }
    retrying(env, |state, env| {
        for (value, &(_, ty, _)) in values.iter().zip(family.defaults) {
            if let JValueOwned::Object(object) = value {
                state.refuse_placeholder_object(env, object, &descriptor(ty))?;
            }
        }
        Ok(())
    })?;
    Ok(values)
}

pub(crate) enum Call<'l> {
    /// `<init>()` of a builder.
    Initialize {
        family: Family,
        receiver: JObject<'l>,
        id: i64,
        session: u64,
    },
    /// `new BlockSetType(name)` or `new WoodType(name, setType)`.
    Short {
        family: Family,
        receiver: JObject<'l>,
        id: i64,
        leading: Vec<JObject<'l>>,
        session: u64,
    },
    /// `copyOf`: a new builder with these fields.
    Copy {
        family: Family,
        fields: Vec<JValueOwned<'l>>,
        session: u64,
    },
    /// `build` and `register`: the record of the identifier's text, the set type and the fields.
    Build {
        family: Family,
        id: JObject<'l>,
        set_type: Option<JObject<'l>>,
        fields: Vec<JValueOwned<'l>>,
        register: bool,
        session: u64,
    },
}

fn family_of(class: &str) -> Option<Family> {
    match class {
        SET | SET_BUILDER => Some(Family::SET),
        WOOD | WOOD_BUILDER => Some(Family::WOOD),
        _ => None,
    }
}

impl<'l> Call<'l> {
    pub(super) fn run(self, env: &mut JNIEnv<'l>) -> Result<JObject<'l>, Fail> {
        env.ensure_local_capacity(64)?;
        match self {
            Self::Initialize {
                family,
                receiver,
                id,
                session,
            } => {
                let values = defaults(env, family)?;
                let names = family.defaults.iter().map(|&(name, ty, _)| (name, ty));
                fill(env, &receiver, id, session, names, &values)?;
                Ok(JObject::null())
            }
            Self::Short {
                family,
                receiver,
                id,
                leading,
                session,
            } => {
                let mut values: Vec<_> = leading.into_iter().map(JValueOwned::Object).collect();
                values.extend(defaults(env, family)?);
                let names = family.components.iter().copied();
                fill(env, &receiver, id, session, names, &values)?;
                Ok(JObject::null())
            }
            Self::Copy {
                family,
                fields,
                session,
            } => {
                let copy = env.new_object(family.builder, "()V", &[])?;
                let id = made(env, &copy, session)?;
                let names = family.defaults.iter().map(|&(name, ty, _)| (name, ty));
                fill(env, &copy, id, session, names, &fields)?;
                Ok(copy)
            }
            Self::Build {
                family,
                id,
                set_type,
                fields,
                register,
                session,
            } => {
                let record = family.record;
                let name = env
                    .call_method(&id, "toString", "()Ljava/lang/String;", &[])?
                    .l()?;
                let mut args = vec![JValueOwned::Object(name)];
                args.extend(set_type.map(JValueOwned::Object));
                args.extend(fields);
                let args: Vec<_> = args.iter().map(JValueOwned::borrow).collect();
                let built = env.new_object(record, constructor(family.components), &args)?;
                // Every field came from a complete builder, so the record knows its components.
                let handle = made(env, &built, session)?;
                retrying(env, |state, _| {
                    state.handles.mark_equipment(handle, true);
                    Ok(())
                })?;
                if !register {
                    return Ok(built);
                }
                let returned = env
                    .call_static_method(
                        record,
                        "register",
                        format!("(L{record};)L{record};"),
                        &[JValue::Object(&built)],
                    )?
                    .l()?;
                Ok(returned)
            }
        }
    }
}

/// The handle of an object `run` has just constructed in this session.
fn made(env: &mut JNIEnv, object: &JObject, session: u64) -> Result<i64, Fail> {
    retrying(env, |state, env| {
        if state.session_id != session {
            return Err(Fail::Refuse("wood type changed session".into()));
        }
        let value = state.decode_value(env, object, "Ljava/lang/Object;")?;
        state
            .handles
            .id(&value)
            .filter(|id| java_allocated(&value) && state.handles.java_origin(*id))
            .ok_or_else(|| Fail::Refuse("unlinked wood type".into()))
    })
}

/// Store `values` in the named fields and mark the object complete.
fn fill<'l>(
    env: &mut JNIEnv<'l>,
    object: &JObject,
    id: i64,
    session: u64,
    names: impl Iterator<Item = (&'static str, &'static str)> + Clone,
    values: &[JValueOwned<'l>],
) -> Result<(), Fail> {
    retrying(env, |state, env| {
        if state.session_id != session || !state.handles.java_origin(id) {
            return Err(Fail::Refuse("stale wood type builder".into()));
        }
        for ((name, ty), value) in names.clone().zip(values) {
            env.set_field(object, name, descriptor(ty), value.borrow())?;
        }
        state.handles.mark_equipment(id, true);
        Ok(())
    })
}

fn handles_route(route: &Route) -> Option<Family> {
    let r = &route.member;
    let family = family_of(&r.owner)?;
    let on_builder = r.owner == family.builder;
    // The canonical constructor, the accessors, the constants (`block_record_answer`),
    // and `WoodType.register` / `BlockSetType.register` (`registers_block_type`, counted)
    // do not belong here.
    let short = constructor(family.leading());
    if on_builder || (route.is_constructor && r.descriptor == short) {
        Some(family)
    } else {
        None
    }
}

fn classes_exact(host: &StdHost, family: Family) -> bool {
    host.game_class_exact(SET)
        && host.game_class_exact(WOOD)
        && host.game_class_exact(PRESSURE)
        && host.game_class_exact(family.builder)
}

impl State {
    /// `object` as an operand of type `ty` whose value the host knows: null, or an instance that
    /// is no counted placeholder. `None` counts the call.
    fn wood_operand<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        args: Option<&JObjectArray>,
        index: usize,
        ty: &str,
    ) -> Result<Option<JObject<'l>>, Fail> {
        let Some(args) = args else {
            return Ok(None);
        };
        let object = env.get_object_array_element(args, index as i32)?;
        if object.is_null() {
            return Ok(Some(object));
        }
        if !self.is_instance_of(env, &object, ty)? {
            return Ok(None);
        }
        // Asked of the object itself: the host's view of a `PressurePlateSensitivity` constant is
        // a counted static read, though the object is the game's own.
        let counted = env
            .call_static_method(
                "decaf/rt/Placeholders",
                "isPlaceholder",
                "(Ljava/lang/Object;)Z",
                &[JValue::Object(&object)],
            )?
            .z()?;
        Ok((!counted).then_some(object))
    }

    /// The complete builder or record `value` is, by its handle.
    fn complete_wood(&self, value: &Value) -> bool {
        java_allocated(value)
            && self.handles.id(value).is_some_and(|id| {
                self.handles.equipment(id)
                    || self
                        .block_record_roots
                        .iter()
                        .any(|((owner, _), root)| matches!(*owner, SET | WOOD) && *root == id)
            })
    }

    /// The fields of a complete builder, or the components of a complete record after its
    /// `leading` ones, in one order.
    fn wood_fields<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        family: Family,
        source: &JObject,
        from_record: bool,
    ) -> Result<Vec<JValueOwned<'l>>, Fail> {
        let trailing = &family.components[family.leading().len()..];
        let mut values = Vec::with_capacity(family.defaults.len());
        for (&(field, ty, _), &(component, _)) in family.defaults.iter().zip(trailing) {
            let name = if from_record { component } else { field };
            values.push(env.get_field(source, name, descriptor(ty))?);
        }
        Ok(values)
    }

    /// The answers of this module, or `None` for the ordinary counted path.
    pub(super) fn wood_builder_answer<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        route: &Route,
        receiver: Option<&Value>,
        recv: &JObject,
        args: Option<&JObjectArray>,
    ) -> Result<Option<Produced<'l>>, Fail> {
        let Some(family) = handles_route(route) else {
            return Ok(None);
        };
        // A builder whose call is counted no longer knows its fields.
        let handle = receiver.and_then(|value| self.handles.id(value));
        let answer = self.wood_call(env, route, family, receiver, recv, args)?;
        match (&answer, handle) {
            (Some(_), _) => self.backend.host_calls += 1,
            (None, Some(id)) => self.handles.mark_equipment(id, false),
            (None, None) => {}
        }
        Ok(answer)
    }

    fn wood_call<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        route: &Route,
        family: Family,
        receiver: Option<&Value>,
        recv: &JObject,
        args: Option<&JObjectArray>,
    ) -> Result<Option<Produced<'l>>, Fail> {
        let r = &route.member;
        let Family {
            builder,
            record,
            defaults,
            ..
        } = family;
        let on_builder = r.owner == builder;
        if !classes_exact(self.backend.host(), family)
            || !self.facts.pinned_fabric_surface()
            || !self.routes.uses_facts(&self.facts)
            || self.mixin_targeted(env, &[builder, PRESSURE])?
            || !env
                .call_static_method("decaf/rt/Carriers", "isWoodBuilderSurface", "()Z", &[])?
                .z()?
        {
            return Ok(None);
        }
        let args = args.filter(|a| !a.is_null());
        let arity = args.map_or(Ok(0), |a| env.get_array_length(a))? as usize;
        let session = self.session_id;
        if route.kind == RouteKind::Static {
            if !on_builder || !recv.is_null() || arity != 1 {
                return Ok(None);
            }
            let source = if r.descriptor == format!("(L{record};)L{builder};") {
                record
            } else if r.descriptor == format!("(L{builder};)L{builder};") {
                builder
            } else {
                return Ok(None);
            };
            if r.name != "copyOf" {
                return Ok(None);
            }
            let Some(object) = self
                .wood_operand(env, args, 0, source)?
                .filter(|value| !value.is_null())
            else {
                return Ok(None);
            };
            let value = self.decode_value(env, &object, &descriptor(source))?;
            if !self.complete_wood(&value) {
                return Ok(None);
            }
            let fields = self.wood_fields(env, family, &object, source == record)?;
            return Ok(Some(Produced::WoodBuilder(Call::Copy {
                family,
                fields,
                session,
            })));
        }
        let Some(receiver) = receiver else {
            return Ok(None);
        };
        if route.kind != RouteKind::Virtual
            || !java_allocated(receiver)
            || !self.is_instance_of(env, recv, &r.owner)?
        {
            return Ok(None);
        }
        let Some(id) = self
            .handles
            .id(receiver)
            .filter(|id| self.handles.java_origin(*id))
        else {
            return Ok(None);
        };
        if route.is_constructor {
            if self.handles.equipment(id) {
                return Ok(None);
            }
            if on_builder {
                return Ok(
                    (r.descriptor == "()V" && arity == 0).then_some(Produced::WoodBuilder(
                        Call::Initialize {
                            family,
                            receiver: env.new_local_ref(recv)?,
                            id,
                            session,
                        },
                    )),
                );
            }
            let mut leading = Vec::new();
            for (index, &(_, ty)) in family.leading().iter().enumerate() {
                let Some(value) = self.wood_operand(env, args, index, ty)? else {
                    return Ok(None);
                };
                leading.push(value);
            }
            return Ok(Some(Produced::WoodBuilder(Call::Short {
                family,
                receiver: env.new_local_ref(recv)?,
                id,
                leading,
                session,
            })));
        }
        if !self.handles.equipment(id) {
            return Ok(None);
        }
        if let Some(&(field, ty, _)) = defaults.iter().find(|&&(field, ty, _)| {
            field == r.name && r.descriptor == format!("({})L{builder};", descriptor(ty))
        }) {
            let value = if ty == "Z" {
                // A counted call's `false` cannot be told from the mod's own.
                if self.backend.host().is_counted_numeric_answered() {
                    return Ok(None);
                }
                let boxed = match args {
                    Some(args) => env.get_object_array_element(args, 0)?,
                    None => return Ok(None),
                };
                if boxed.is_null() || !self.is_instance_of(env, &boxed, "java/lang/Boolean")? {
                    return Ok(None);
                }
                env.call_method(&boxed, "booleanValue", "()Z", &[])?
            } else {
                match self.wood_operand(env, args, 0, ty)? {
                    Some(value) => JValueOwned::Object(value),
                    None => return Ok(None),
                }
            };
            env.set_field(recv, field, descriptor(ty), value.borrow())?;
            return Ok(Some(Produced::GlobalObject(env.new_local_ref(recv)?)));
        }
        let register = r.name == "register";
        let takes: String = family.leading()[1..]
            .iter()
            .map(|(_, ty)| descriptor(ty))
            .collect();
        if (!register && r.name != "build")
            || r.descriptor != format!("(L{IDENTIFIER};{takes})L{record};")
        {
            return Ok(None);
        }
        // `id.toString()` of null throws, so it is counted.
        let Some(name) = self
            .wood_operand(env, args, 0, IDENTIFIER)?
            .filter(|value| !value.is_null())
        else {
            return Ok(None);
        };
        let set_type = if takes.is_empty() {
            None
        } else {
            match self.wood_operand(env, args, 1, SET)? {
                Some(value) => Some(value),
                None => return Ok(None),
            }
        };
        let fields = self.wood_fields(env, family, recv, false)?;
        Ok(Some(Produced::WoodBuilder(Call::Build {
            family,
            id: name,
            set_type,
            fields,
            register,
            session,
        })))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use horizon_native_java::{GameMixins, Selection};
    use std::collections::{BTreeMap, BTreeSet};

    fn make_route(kind: RouteKind, owner: &str, name: &str, descriptor: &str) -> Arc<Route> {
        let mut state = State::new(StdHost::with_counted_history(), Facts::default())
            .with_routes([RouteSpec {
                kind,
                member: MethodRef {
                    owner: owner.into(),
                    name: name.into(),
                    descriptor: descriptor.into(),
                },
            }])
            .unwrap();
        state.ensure_models_bound().unwrap();
        Arc::clone(state.route(0).unwrap())
    }

    #[test]
    fn register_routes_stay_out_of_wood_builders_and_count_on_dispatch() {
        // Positive: WoodType.register and BlockSetType.register are NOT intercepted by
        // wood_builder_answer, so they fall through to dispatch_answer -> registers_block_type
        // and record the undelivered TYPES.put count.
        for owner in [SET, WOOD] {
            let desc = format!("(L{owner};)L{owner};");
            let route = make_route(RouteKind::Static, owner, "register", &desc);
            assert!(
                handles_route(&route).is_none(),
                "{owner}#register must fall through to counted dispatch"
            );
            let mut state = State::new(StdHost::with_counted_history(), Facts::default())
                .with_routes([RouteSpec {
                    kind: RouteKind::Static,
                    member: route.member.clone(),
                }])
                .unwrap();
            state.ensure_models_bound().unwrap();
            let made = state.java_object(owner).unwrap();
            let before = state.host().unknown_host_call_count();
            let r = Arc::clone(state.route(0).unwrap());
            let answer = state
                .backend
                .dispatch(&r, None, std::slice::from_ref(&made), &[])
                .unwrap();
            assert_eq!(answer, made);
            assert_eq!(state.host().unknown_host_call_count(), before + 1);
        }
        // Negative twin: builder methods and short constructors ARE handled here.
        let builder_reg = make_route(
            RouteKind::Virtual,
            SET_BUILDER,
            "register",
            &format!("(L{IDENTIFIER};)L{SET};"),
        );
        assert!(handles_route(&builder_reg).is_some());
        let short_set = make_route(RouteKind::Virtual, SET, "<init>", "(Ljava/lang/String;)V");
        assert!(handles_route(&short_set).is_some());
        let short_wood = make_route(
            RouteKind::Virtual,
            WOOD,
            "<init>",
            &format!("(Ljava/lang/String;L{SET};)V"),
        );
        assert!(handles_route(&short_wood).is_some());
    }

    #[test]
    fn pressure_plate_sensitivity_mixin_closes_wood_builders() {
        let mut host = StdHost::with_counted_history();
        assert!(classes_exact(&host, Family::SET));
        assert!(classes_exact(&host, Family::WOOD));

        // Negative twin: an unrelated incomplete target leaves both families open.
        let mut unrelated = Selection::build(&BTreeMap::new(), Vec::new(), &|_| None);
        unrelated.mark_incomplete(&BTreeSet::from(
            ["net/minecraft/world/item/Item".to_owned()],
        ));
        host.install_game_mixins(GameMixins::Selected(Arc::new(unrelated)));
        assert!(classes_exact(&host, Family::SET));
        assert!(classes_exact(&host, Family::WOOD));

        // Positive: a Mixin / incomplete selection on PressurePlateSensitivity closes wood builders.
        let mut targeting_pressure = Selection::build(&BTreeMap::new(), Vec::new(), &|_| None);
        targeting_pressure.mark_incomplete(&BTreeSet::from([PRESSURE.to_owned()]));
        host.install_game_mixins(GameMixins::Selected(Arc::new(targeting_pressure)));
        assert!(!classes_exact(&host, Family::SET));
        assert!(!classes_exact(&host, Family::WOOD));
    }
}

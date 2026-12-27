//! The boxed, pinned Fabric surface only. Keep Java objects intact until
//! the state borrow has ended. A factory, constructor or consumer may load
//! classes, initialize another lookup, fail or recursively enter the bridge.
use super::*;

const TRANSFER: &str = "decaf/rt/fabric/TransferApi";
const MOD_EVENTS: &str = "decaf/rt/fabric/ModEvents";
const ARRAY_BACKED: &str =
    "(Ljava/lang/Class;Ljava/util/function/Function;)Lnet/fabricmc/fabric/api/event/Event;";
/// The overload with an invoker for an event without listeners.
const ARRAY_BACKED_EMPTY: &str = "(Ljava/lang/Class;Ljava/lang/Object;Ljava/util/function/Function;)Lnet/fabricmc/fabric/api/event/Event;";
const BLOCK_LOOKUP: &str = "net/fabricmc/fabric/api/lookup/v1/block/BlockApiLookup";
const ITEM_LOOKUP: &str = "net/fabricmc/fabric/api/lookup/v1/item/ItemApiLookup";
const LOOKUP_MAP: &str = "net/fabricmc/fabric/api/lookup/v1/custom/ApiLookupMap";
const PROVIDER_MAP: &str = "net/fabricmc/fabric/api/lookup/v1/custom/ApiProviderMap";
const STORAGE: &str = "net/fabricmc/fabric/api/transfer/v1/storage/Storage";

fn factory(member: &MethodRef) -> Option<i32> {
    match (
        member.owner.as_str(),
        member.name.as_str(),
        member.descriptor.as_str(),
    ) {
        (
            BLOCK_LOOKUP,
            "get",
            "(Lnet/minecraft/resources/Identifier;Ljava/lang/Class;Ljava/lang/Class;)Lnet/fabricmc/fabric/api/lookup/v1/block/BlockApiLookup;",
        ) => Some(0),
        (
            ITEM_LOOKUP,
            "get",
            "(Lnet/minecraft/resources/Identifier;Ljava/lang/Class;Ljava/lang/Class;)Lnet/fabricmc/fabric/api/lookup/v1/item/ItemApiLookup;",
        ) => Some(1),
        (
            LOOKUP_MAP,
            "create",
            "(Lnet/fabricmc/fabric/api/lookup/v1/custom/ApiLookupMap$LookupConstructor;)Lnet/fabricmc/fabric/api/lookup/v1/custom/ApiLookupMap;",
        ) => Some(2),
        (PROVIDER_MAP, "create", "()Lnet/fabricmc/fabric/api/lookup/v1/custom/ApiProviderMap;") => {
            Some(3)
        }
        (STORAGE, "asClass", "()Ljava/lang/Class;") => Some(4),
        _ => None,
    }
}

pub(super) fn static_root(h: &HostRef) -> bool {
    h.canonical()
        && match h.kind() {
            HostKind::GameRegistryObject => matches!(
                h.key(),
                "game/fluid/minecraft:water"
                    | "game/fluid/minecraft:lava"
                    | "game/fluid/minecraft:empty"
            ),
            HostKind::CauldronLevels => h.key().is_empty(),
            _ => false,
        }
}

pub(crate) enum Call<'l> {
    Colors(colors::Call<'l>),
    CombinedEvent {
        value: Value,
        component: JObject<'l>,
        factory: JObject<'l>,
    },
    /// An event for a mod's own callback type: its first factory call.
    ModEvent {
        value: Value,
        component: JObject<'l>,
        /// The three-argument overload's empty invoker, which may be null.
        empty: Option<JObject<'l>>,
        /// May be null with an empty invoker: Fabric first calls it for two listeners.
        factory: JObject<'l>,
    },
    /// A listener the host has already recorded for such an event.
    ModListener {
        event: JObject<'l>,
        listener: JObject<'l>,
    },
    Factory {
        operation: i32,
        args: JObject<'l>,
    },
}

impl<'l> Call<'l> {
    pub(super) fn run(self, env: &mut JNIEnv<'l>) -> Result<JObject<'l>, Fail> {
        match self {
            Self::Colors(call) => call.run(env),
            Self::CombinedEvent {
                value,
                component,
                factory,
            } => {
                // ArrayBackedEvent.<init> runs update before publishing the
                // event. The factory can reenter the bridge or throw.
                let initial = env
                    .call_static_method(
                        TRANSFER,
                        "initialInvoker",
                        "(Ljava/lang/Class;Ljava/util/function/Function;)[Ljava/lang/Object;",
                        &[JValue::Object(&component), JValue::Object(&factory)],
                    )?
                    .l()?;
                let event = retrying(env, |state, env| {
                    state.encode_value(env, value.clone(), "Lnet/fabricmc/fabric/api/event/Event;")
                })?;
                env.set_field(
                    &event,
                    "decaf$combinedFactory",
                    "Ljava/lang/Object;",
                    JValue::Object(&factory),
                )?;
                env.set_field(
                    &event,
                    "decaf$combinedState",
                    "Ljava/lang/Object;",
                    JValue::Object(&initial),
                )?;
                Ok(event)
            }
            Self::ModEvent {
                value,
                component,
                empty,
                factory,
            } => {
                let events = match &empty {
                    None => env.call_static_method(
                        MOD_EVENTS,
                        "create",
                        "(Ljava/lang/Class;Ljava/util/function/Function;)Ljava/lang/Object;",
                        &[JValue::Object(&component), JValue::Object(&factory)],
                    )?,
                    Some(empty) => env.call_static_method(
                        MOD_EVENTS,
                        "create",
                        "(Ljava/lang/Class;Ljava/lang/Object;Ljava/util/function/Function;)Ljava/lang/Object;",
                        &[
                            JValue::Object(&component),
                            JValue::Object(empty),
                            JValue::Object(&factory),
                        ],
                    )?,
                }
                .l()?;
                let event = retrying(env, |state, env| {
                    state.encode_value(env, value.clone(), "Lnet/fabricmc/fabric/api/event/Event;")
                })?;
                // Null: an event Decaf cannot follow. Its `invoker()` stays refused.
                if !events.is_null() {
                    env.set_field(
                        &event,
                        "decaf$combinedState",
                        "Ljava/lang/Object;",
                        JValue::Object(&events),
                    )?;
                }
                Ok(event)
            }
            Self::ModListener { event, listener } => {
                env.call_static_method(
                    MOD_EVENTS,
                    "register",
                    "(Ljava/lang/Object;Ljava/lang/Object;)V",
                    &[JValue::Object(&event), JValue::Object(&listener)],
                )?;
                Ok(JObject::null())
            }
            Self::Factory { operation, args } => Ok(env
                .call_static_method(
                    TRANSFER,
                    "factory",
                    "(I[Ljava/lang/Object;)Ljava/lang/Object;",
                    &[JValue::Int(operation), JValue::Object(&args)],
                )?
                .l()?),
        }
    }
}

pub(super) fn active(env: &mut JNIEnv) -> Result<bool, Fail> {
    match env
        .call_static_method(TRANSFER, "status", "()I", &[])?
        .i()?
    {
        0 => Ok(false),
        1 => Ok(true),
        _ => Err(Fail::Refuse(
            "unverified or retired Fabric transfer implementation set".into(),
        )),
    }
}

pub(super) fn arguments<'a, 'l>(
    env: &JNIEnv,
    args: Option<&'a JObjectArray<'l>>,
    expected: usize,
) -> Result<&'a JObjectArray<'l>, Fail> {
    let args = args
        .filter(|a| !a.is_null())
        .ok_or_else(|| Fail::Refuse("missing transfer arguments".into()))?;
    if env.get_array_length(args)? as usize != expected {
        return Err(Fail::Refuse("wrong transfer arity".into()));
    }
    Ok(args)
}

fn nullable_kind(value: &Value, kind: HostKind) -> bool {
    matches!(value, Value::Ref(None)) || matches!(value, Value::Host(h) if h.kind() == kind)
}

fn event_state<'l>(env: &mut JNIEnv<'l>, event: &JObject) -> Result<JObject<'l>, Fail> {
    Ok(env
        .get_field(event, "decaf$combinedState", "Ljava/lang/Object;")?
        .l()?)
}

fn unsupported(env: &mut JNIEnv, event: &JObject) -> Result<bool, Fail> {
    Ok(env.get_field(event, "unsupported", "Z")?.z()?)
}

fn default_phase(phase: &Value) -> bool {
    matches!(phase, Value::Host(h)
        if matches!(h.kind(), HostKind::Identifier | HostKind::FabricStaticIdentifier)
            && h.key() == "fabric:default")
}

fn null_operand(message: &str) -> Fail {
    Fail::Throw {
        class: "java/lang/NullPointerException".into(),
        message: Some(message.into()),
    }
}

impl State {
    pub(crate) fn supports_transfer_api(&self) -> bool {
        self.facts.pinned_fabric_surface() && self.routes.uses_facts(&self.facts)
    }

    pub(super) fn transfer_answer<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        route: &Route,
        receiver: Option<&Value>,
        recv: &JObject,
        args: Option<&JObjectArray>,
    ) -> Result<Option<Produced<'l>>, Fail> {
        let member = &route.member;
        let value = match route.kind {
            // Preserve the host event serial, listener accounting and counted
            // unsupported invocations. The exact combined event also keeps
            // its factory, for exactly the lifetime of the JVM event.
            RouteKind::Static
                if member.owner == "net/fabricmc/fabric/api/event/EventFactory"
                    && member.name == "createArrayBacked"
                    && matches!(
                        member.descriptor.as_str(),
                        ARRAY_BACKED | ARRAY_BACKED_EMPTY
                    )
                    && self.supports_transfer_api() =>
            {
                let with_empty = member.descriptor == ARRAY_BACKED_EMPTY;
                let args = arguments(env, args, if with_empty { 3 } else { 2 })?;
                let ty = env.get_object_array_element(args, 0)?;
                let mut has_type = |owner: &str, name: &str| -> Result<bool, Fail> {
                    Ok(env
                        .call_static_method(
                            owner,
                            name,
                            "(Ljava/lang/Object;)Z",
                            &[JValue::Object(&ty)],
                        )?
                        .z()?)
                };
                let combined = !with_empty && has_type(TRANSFER, "combinedType")?;
                if !combined && !has_type(MOD_EVENTS, "component")? {
                    return Ok(None);
                }
                if !recv.is_null() {
                    return Err(Fail::Refuse("static combined event with receiver".into()));
                }
                let empty = if with_empty {
                    Some(env.get_object_array_element(args, 1)?)
                } else {
                    None
                };
                let factory = env.get_object_array_element(args, if with_empty { 2 } else { 1 })?;
                let decoded = self.args(env, args, &route.params, None)?;
                Door::Host.refuse_placeholder_arguments(&decoded)?;
                if factory.is_null() {
                    if !with_empty {
                        return Err(Fail::Refuse("null combined event factory".into()));
                    }
                } else if !self.is_instance_of(env, &factory, "java/util/function/Function")? {
                    return Err(Fail::Refuse("wrong combined event factory".into()));
                }
                let value = self.backend.dispatch(route, None, &decoded, &[])?;
                if !matches!(&value, Value::Host(h) if h.kind() == HostKind::FabricEvent) {
                    return Ok(Some(Produced::Value(value, Arc::clone(&route.result))));
                }
                return Ok(Some(Produced::Transfer(if combined {
                    Call::CombinedEvent {
                        value,
                        component: ty,
                        factory,
                    }
                } else {
                    Call::ModEvent {
                        value,
                        component: ty,
                        empty,
                        factory,
                    }
                })));
            }
            RouteKind::Static => {
                let Some(operation) = factory(member) else {
                    return Ok(None);
                };
                if !self.supports_transfer_api() || !active(env)? {
                    return Ok(None);
                }
                if !recv.is_null() {
                    return Err(Fail::Refuse("static lookup with receiver".into()));
                }
                let args = arguments(env, args, route.params.len())?;
                let decoded = self.args(env, args, &route.params, None)?;
                Door::Host.refuse_placeholder_arguments(&decoded)?;
                match (operation, decoded.as_slice()) {
                    (0 | 1, [id, api, ctx])
                        if (nullable_kind(id, HostKind::Identifier)
                            || nullable_kind(id, HostKind::FabricStaticIdentifier))
                            && nullable_kind(api, HostKind::Class)
                            && nullable_kind(ctx, HostKind::Class) => {}
                    (2, [_]) | (3 | 4, []) => {}
                    _ => return Err(Fail::Refuse("unverified Fabric lookup operands".into())),
                }
                let args = env.new_local_ref(args)?;
                self.backend.host_calls += 1;
                return Ok(Some(Produced::Transfer(Call::Factory { operation, args })));
            }
            RouteKind::StaticField => StdHost::transfer_static_field(member),
            RouteKind::Virtual => {
                let Some(receiver @ Value::Host(h)) = receiver else {
                    return Ok(None);
                };
                let event = route.host_member(Some(receiver));
                if h.kind() == HostKind::FabricEvent
                    && self.supports_transfer_api()
                    && event.owner == "net/fabricmc/fabric/api/event/Event"
                    && matches!(
                        event.name.as_str(),
                        "invoker" | "register" | "addPhaseOrdering"
                    )
                {
                    let state = event_state(env, recv)?;
                    if !state.is_null() && self.is_instance_of(env, &state, MOD_EVENTS)? {
                        return self.mod_event_answer(env, route, event, state, args);
                    }
                    if !state.is_null() {
                        let state = JObjectArray::from(state);
                        if event.name == "invoker" && event.descriptor == "()Ljava/lang/Object;" {
                            arguments(env, args, 0)?;
                            if env.get_object_array_element(&state, 0)?.is_null() {
                                return Err(Fail::Refuse(
                                    "combined event changed after creation".into(),
                                ));
                            }
                            self.backend.host_calls += 1;
                            return Ok(Some(Produced::GlobalObject(
                                env.get_object_array_element(&state, 1)?,
                            )));
                        }
                        // Listener accounting below does not rebuild Fabric's handlers.
                        // Invalidate the initial snapshot before any mutation.
                        env.set_object_array_element(&state, 0, JObject::null())?;
                    }
                }
                if h.kind() != HostKind::BlockStateProperty {
                    return Ok(None);
                }
                StdHost::transfer_accessor(receiver, member)
            }
            RouteKind::InstanceField => None,
        };
        let Some(value) = value else {
            return Ok(None);
        };
        if !self.supports_transfer_api() || !active(env)? {
            return Ok(None);
        }
        if route.kind == RouteKind::Virtual {
            arguments(env, args, 0)?;
        } else if !recv.is_null() || args.is_some() {
            return Err(Fail::Refuse("malformed transfer static field read".into()));
        }
        // w1220-p1b (review P2-1): a captured static only while the launch's selected game
        // Mixins leave its owner as vanilla builds it, and `ColorCollection` too for the
        // `Items.DYED_*` records. `Fluids` has this rule with transfer off as well
        // (`vanilla_statics.rs`), so turning transfer on must not lift it.
        let value_classes: &[&str] = if StdHost::dyed_items(&value).is_some() {
            &[COLOR_COLLECTION]
        } else {
            &[]
        };
        if route.kind == RouteKind::StaticField
            && !self.selected_mixins_leave(
                &route.member.owner,
                &route.member.name,
                &route.member.descriptor,
                value_classes,
            )
        {
            return Ok(None);
        }
        let value = self.downgrade_unshimmed_answer(env, route, value)?;
        self.backend.host_calls += 1;
        if let Some(items) = StdHost::dyed_items(&value) {
            if let Some(record) = self.existing_dyed_record(env, &value)? {
                return Ok(Some(Produced::GlobalObject(record)));
            }
            return Ok(Some(Produced::Transfer(Call::Colors(colors::Call::Dyed(
                value,
                items,
                "Lnet/minecraft/world/item/Item;",
            )))));
        }
        Ok(Some(Produced::Value(value, Arc::clone(&route.result))))
    }

    /// `member` on an event whose listeners the JVM keeps. None leaves the call to the host: a
    /// registration it must record first ([`Self::mod_event_listener`]), or an event used in a
    /// way Decaf does not follow, whose `invoker()` the host's marker answer then refuses.
    fn mod_event_answer<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        route: &Route,
        member: &MethodRef,
        event: JObject<'l>,
        args: Option<&JObjectArray>,
    ) -> Result<Option<Produced<'l>>, Fail> {
        if unsupported(env, &event)? {
            return Ok(None);
        }
        if member.name == "invoker" {
            arguments(env, args, 0)?;
            self.backend.host_calls += 1;
            return Ok(Some(Produced::GlobalObject(
                env.get_field(&event, "invoker", "Ljava/lang/Object;")?
                    .l()?,
            )));
        }
        // A null or self ordering throws before Fabric mutates the event. Let
        // the host validate it and retire this invoker only on a normal return.
        if member.name == "addPhaseOrdering" {
            return Ok(None);
        }
        let last = route.params.len().saturating_sub(1);
        let mut followed = member.name == "register";
        if followed {
            // Fabric checks the phase, then the listener, before it changes anything.
            let args = arguments(env, args, route.params.len())?;
            let decoded = self.args(env, args, &route.params, None)?;
            Door::Host.refuse_placeholder_arguments(&decoded)?;
            if last == 1 && matches!(decoded[0], Value::Ref(None)) {
                return Err(null_operand(
                    "Tried to register a listener for a null phase!",
                ));
            }
            let listener = env.get_object_array_element(args, last as i32)?;
            if listener.is_null() {
                return Err(null_operand("Tried to register a null listener!"));
            }
            followed = last == 0 || default_phase(&decoded[0]);
            let ty = env.get_field(&event, "type", "Ljava/lang/Class;")?.l()?;
            if followed && !env.is_instance_of(&listener, JClass::from(ty))? {
                // The typed array refuses it: ArrayStoreException, and nothing to record.
                return Ok(Some(Produced::Transfer(Call::ModListener {
                    event,
                    listener,
                })));
            }
        }
        if !followed {
            env.set_field(&event, "unsupported", "Z", JValue::Bool(1))?;
        }
        Ok(None)
    }

    /// Commit a registration or a phase ordering after the host accepts it.
    pub(super) fn mod_event_listener<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        route: &Route,
        receiver: Option<&Value>,
        recv: &JObject,
        args: Option<&JObjectArray>,
        answer: &Value,
    ) -> Result<Option<Produced<'l>>, Fail> {
        if !matches!(receiver, Some(Value::Host(h)) if h.kind() == HostKind::FabricEvent)
            || !matches!(answer, Value::Void)
            || !self.supports_transfer_api()
        {
            return Ok(None);
        }
        let member = route.host_member(receiver);
        if member.owner != "net/fabricmc/fabric/api/event/Event"
            || !matches!(member.name.as_str(), "register" | "addPhaseOrdering")
        {
            return Ok(None);
        }
        let event = event_state(env, recv)?;
        if event.is_null()
            || !self.is_instance_of(env, &event, MOD_EVENTS)?
            || unsupported(env, &event)?
        {
            return Ok(None);
        }
        if member.name == "addPhaseOrdering" {
            env.set_field(&event, "unsupported", "Z", JValue::Bool(1))?;
            return Ok(None);
        }
        let args = arguments(env, args, route.params.len())?;
        let listener = env.get_object_array_element(args, route.params.len() as i32 - 1)?;
        Ok(Some(Produced::Transfer(Call::ModListener {
            event,
            listener,
        })))
    }
}

pub(super) extern "system" fn check_operand(mut env: JNIEnv, _class: JClass, operand: JObject) {
    native_call(
        &mut env,
        (),
        |_| "Fabric transfer method entry".to_owned(),
        |state, env| {
            if !state.supports_transfer_api() || !active(env)? {
                return Err(Fail::Refuse("inactive Fabric transfer method".into()));
            }
            let value = state.decode_value(env, &operand, "Ljava/lang/Object;")?;
            Door::Host.refuse_placeholder_arguments(&[value])
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parent_event_getter_cannot_skip_initialization() {
        let mut state = State::try_new(StdHost::with_counted_history(), Facts::default()).unwrap();
        let id = state
            .routes
            .link(RouteSpec {
                kind: RouteKind::StaticField,
                member: MethodRef {
                    owner: "net/fabricmc/fabric/api/transfer/v1/fluid/FluidStorage".into(),
                    name: "GENERAL_COMBINED_PROVIDER".into(),
                    descriptor: "Lnet/fabricmc/fabric/api/event/Event;".into(),
                },
            })
            .unwrap();
        let route = Arc::clone(state.route(id).unwrap());
        let before = state.backend.host().unknown_host_call_count();
        let value = state.backend.dispatch(&route, None, &[], &[]).unwrap();
        assert!(placeholder_call(&value).is_some());
        assert_eq!(state.backend.host().unknown_host_call_count(), before + 1);
    }

    #[test]
    fn the_host_records_an_event_for_both_array_backed_overloads() {
        let mut state = State::try_new(StdHost::with_counted_history(), Facts::default()).unwrap();
        let before = state.backend.host().unknown_host_call_count();
        for (descriptor, arity) in [(ARRAY_BACKED, 2), (ARRAY_BACKED_EMPTY, 3)] {
            let id = state
                .routes
                .link(RouteSpec {
                    kind: RouteKind::Static,
                    member: MethodRef {
                        owner: "net/fabricmc/fabric/api/event/EventFactory".into(),
                        name: "createArrayBacked".into(),
                        descriptor: descriptor.into(),
                    },
                })
                .unwrap();
            let route = Arc::clone(state.route(id).unwrap());
            assert_eq!(route.params.len(), arity);
            let args = vec![Value::Ref(None); arity];
            let event = state.backend.dispatch(&route, None, &args, &[]).unwrap();
            assert!(matches!(&event, Value::Host(h) if h.kind() == HostKind::FabricEvent));
        }
        assert_eq!(state.backend.host().unknown_host_call_count(), before);
    }

    #[test]
    fn only_fabrics_default_phase_is_followed() {
        let id = |kind, key: &str| Value::Host(HostRef::new(kind, key));
        assert!(default_phase(&id(HostKind::Identifier, "fabric:default")));
        assert!(default_phase(&id(
            HostKind::FabricStaticIdentifier,
            "fabric:default"
        )));
        assert!(!default_phase(&id(HostKind::Identifier, "fabric:early")));
        assert!(!default_phase(&id(HostKind::ResourceKey, "fabric:default")));
        assert!(!default_phase(&Value::Ref(Some("fabric:default".into()))));
        assert!(!default_phase(&Value::Ref(None)));
    }

    #[test]
    fn only_the_five_exact_factories() {
        let mut member = MethodRef {
            owner: STORAGE.into(),
            name: "asClass".into(),
            descriptor: "()Ljava/lang/Class;".into(),
        };
        assert_eq!(factory(&member), Some(4));
        member.descriptor = "()Ljava/lang/Object;".into();
        assert_eq!(factory(&member), None);
        member.owner = LOOKUP_MAP.into();
        member.name = "create".into();
        member.descriptor = "(Lnet/fabricmc/fabric/api/lookup/v1/custom/ApiLookupMap$LookupFactory;)Lnet/fabricmc/fabric/api/lookup/v1/custom/ApiLookupMap;".into();
        assert_eq!(factory(&member), None);
        member.descriptor = member
            .descriptor
            .replace("$LookupFactory", "$LookupConstructor");
        assert_eq!(factory(&member), Some(2));
        member.owner = ITEM_LOOKUP.into();
        member.name = "get".into();
        member.descriptor = format!(
            "(Lnet/minecraft/resources/Identifier;Ljava/lang/Class;Ljava/lang/Class;)L{ITEM_LOOKUP};"
        );
        assert_eq!(factory(&member), Some(1));
        member.owner = BLOCK_LOOKUP.into();
        assert_eq!(factory(&member), None);
        member.descriptor = member.descriptor.replace(ITEM_LOOKUP, BLOCK_LOOKUP);
        assert_eq!(factory(&member), Some(0));
        member.owner = PROVIDER_MAP.into();
        member.name = "create".into();
        member.descriptor = format!("()L{PROVIDER_MAP};");
        assert_eq!(factory(&member), Some(3));
    }

    #[test]
    fn only_proven_roots_and_no_marker_strings() {
        assert!(static_root(&HostRef::new(
            HostKind::GameRegistryObject,
            "game/fluid/minecraft:water"
        )));
        assert!(!static_root(&HostRef::new(
            HostKind::GameRegistryObject,
            "game/fluid/minecraft:flowing_water"
        )));
        assert!(!static_root(&HostRef::new(
            HostKind::GameTransient,
            "game/fluid/minecraft:water"
        )));
        assert!(!static_root(&HostRef::new(
            HostKind::CauldronLevels,
            "other"
        )));
        assert!(!nullable_kind(
            &Value::Ref(Some("fabric:sided_item_storage".into())),
            HostKind::Identifier
        ));
    }
}

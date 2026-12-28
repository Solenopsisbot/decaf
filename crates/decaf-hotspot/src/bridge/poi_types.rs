//! JVM-owned 26.3 `PoiType` records: a mod's own `new PoiType(states, tickets, range)`, such as
//! Waystones' two `Collectors.toSet()` registrations.
//!
//! 26.3's `PoiType` is a final record. Its constructor is `Record.<init>`, `Set.copyOf(states)`
//! and three field stores, its accessors read those fields, and `is(state)` is
//! `matchingStates.contains(state)` (bytecode of `26.3.jar`). So the JVM object keeps the real
//! `Set.copyOf` result and both numbers in its real fields.
//!
//! The copy hashes and compares every element. The constructor is answered only when each one is
//! a verified state, whose `hashCode` and `equals` the bridge answers as 26.3 does
//! (`block_states.rs`), and when walking the given set runs JDK or Guava code only.
//! Any other set keeps the counted constructor, and so do the reads of that object.
//!
//! `PoiTypes.getBlockStates(block)`, which VillagersPlus passes to that constructor, is
//! `ImmutableSet.copyOf(block.getStateDefinition().getPossibleStates())`. For a block whose
//! definition the host verified, the parent's Guava makes that copy from the definition's own
//! list: the block's real state objects, in the game's order, in a new set for each call. The
//! host decides which calls these are (`hotspot_api/blocks/poi_states.rs`).
//!
//! `PoiTypes.registerBlockStates(holder, states)`, which Balm reaches through a static
//! `@Invoker`, puts each state in `TYPE_BY_STATE` and throws on the first one that was already
//! there, after replacing its holder (`poi_states.rs` has the body). For a set of verified states
//! those writes are kept here, each the mod's own state object and holder object. A verified
//! state belongs to a mod's block, so vanilla's own entries, written before any mod ran, cannot
//! hold it. The entries are not the map: what `TYPE_BY_STATE` holds stays counted, and so do
//! `forState` and `hasPoi` of a state with no entry. Once the game may have put states there that
//! this module did not see ([`exposes`]), the entries answer nothing more, and
//! `registerBlockStates`, which acts on the previous holder, is not answered.
//!
//! `TYPE_BY_STATE.put(state, holder)`, by a mod whose access widener opens the field
//! (VillagersPlus), is the same write without that check, and is kept in the same entries
//! (`decaf.rt.placeholder.PoiMapWrites`). It replaces the holder whatever the map held, so
//! unseen states make only its answer unknown. Every other use of the map is refused and may have
//! changed it. The read of the field is counted at the first such use, not before: the reference
//! itself is known ([`State::poi_map_read`]).
//!
//! `PoiTypes.register` (Magnum Torch, through Puzzles Lib) and Fabric API's
//! `PoiHelper.register(id, tickets, range, blocks...)` (Chef's Delight) are answered by running
//! their own steps, each through its own route: the constructor above, `Registry.register`,
//! `Registry.getOrThrow` and the writes of `registerBlockStates` ([`Registration`]). The entries so
//! hold the registry's own holder. The operands are checked before the first step
//! ([`State::poi_register`]). A step that counts all the same ends the answer: the whole call is
//! then counted, and the map unseen, as for any call this module does not answer.
//!
//! WorldWeaver's `PoiTypeMixin` adds `PoiTypeExtension` to the record. A mod's test, cast and
//! `wover_setTag` of it are answered for a type whose constructor was answered here and for one the
//! game registered itself (`HostRef::is_vanilla_poi_type`), while the launch's files are the pinned
//! ones (`StdHost::jvm_poi_extension_exact`). The tag is counted as
//! not delivered and not kept: `is` stays counted under that Mixin, and `wover_getTag` refuses.
//!
//! This says nothing about a registry or a world. Sunrise gets no point of interest map, which
//! every answered write counts under a key of its own, and so does every type registered by such
//! a call. A vanilla type crosses as an object with no contents: its accessors and `is` stay with
//! the host, which counts them, and so do this record's `equals`, `hashCode` and `toString`.
use super::*;
use hotspot_api::blocks::{DEFINITION, STATE};

pub(super) const OWNER: &str = "net/minecraft/world/entity/ai/village/poi/PoiType";
const SET_DESC: &str = "Ljava/util/Set;";
const STATE_DESC: &str = "Lnet/minecraft/world/level/block/state/BlockState;";
const CTOR: &str = "(Ljava/util/Set;II)V";
const FIELDS: [(&str, &str); 3] = [
    ("matchingStates", SET_DESC),
    ("maxTickets", "I"),
    ("validRange", "I"),
];
/// `Handles::record`: [`CTOR`] stored the fields of this handle generation.
const KIND_POI_TYPE: u8 = 31;
const POI_TYPES: &str = "net/minecraft/world/entity/ai/village/poi/PoiTypes";
const REGISTER: &str = "registerBlockStates";
const REGISTER_DESC: &str = "(Lnet/minecraft/core/Holder;Ljava/util/Set;)V";
const TYPE_DESC: &str = "Lnet/minecraft/world/entity/ai/village/poi/PoiType;";
const TYPE_REGISTER_DESC: &str = "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/ResourceKey;Ljava/util/Set;II)Lnet/minecraft/world/entity/ai/village/poi/PoiType;";
const HELPER_REGISTER_DESC: &str = "(Lnet/minecraft/resources/Identifier;II[Lnet/minecraft/world/level/block/Block;)Lnet/minecraft/world/entity/ai/village/poi/PoiType;";
const BLOCK_DESC: &str = "Lnet/minecraft/world/level/block/Block;";
const HOLDER_GETTER: &str = "net/minecraft/core/HolderGetter";
const GET_OR_THROW: &str =
    "(Lnet/minecraft/resources/ResourceKey;)Lnet/minecraft/core/Holder$Reference;";
const HOLDER: &str = "net/minecraft/core/Holder";
const HOLDER_DESC: &str = "Lnet/minecraft/core/Holder;";
const TAG_KEY: &str = "net/minecraft/tags/TagKey";
const TAG_KEY_DESC: &str = "Lnet/minecraft/tags/TagKey;";
/// Sets whose `toArray` and iteration run no mod code. The class must be exactly one of these,
/// from the parent loader: a mod's subclass may override either.
const COPIED: [&str; 8] = [
    "java/util/HashSet",
    "java/util/LinkedHashSet",
    "java/util/ImmutableCollections$Set12",
    "java/util/ImmutableCollections$SetN",
    "java/util/Collections$EmptySet",
    "java/util/Collections$SingletonSet",
    "com/google/common/collect/RegularImmutableSet",
    "com/google/common/collect/SingletonImmutableSet",
];

/// One entry of `TYPE_BY_STATE` a mod's call wrote. The references keep both objects, and so their
/// identities, for the session, as the static map keeps them for the game's.
pub(super) struct Entry {
    state: GlobalRef,
    holder: GlobalRef,
}

/// What `registerBlockStates` did with its operands.
enum Recorded {
    /// Not modelled. Nothing was written.
    Unknown,
    All,
    /// This state had an entry: it and the ones before it are written.
    Duplicate(GlobalRef),
}

/// `Bridge.POI_PUT_REFUSED`, `POI_PUT_KNOWN` and `POI_PUT_UNKNOWN`.
const PUT_REFUSED: jint = 0;
const PUT_KNOWN: jint = 1;
const PUT_UNKNOWN: jint = 2;

/// The key of a class tweaker's counted read of `TYPE_BY_STATE`, as [`placeholder_key`] writes it.
pub(super) const MAP_KEY: &str =
    r#"["net/minecraft/world/entity/ai/village/poi/PoiTypes","TYPE_BY_STATE",":Ljava/util/Map;"]"#;
/// The object such a read hands out while its puts can be kept.
const MAP_WRITES: &str = "decaf/rt/placeholder/PoiMapWrites";
/// Fabric API's helper, which passes a mod's states to `PoiTypes.register`.
const POI_HELPER: &str = "net/fabricmc/fabric/api/object/builder/v1/world/poi/PoiHelper";

/// What a kept `TYPE_BY_STATE.put` answers.
enum Previous {
    Known(Option<GlobalRef>),
    /// The map may have held a holder this module never saw.
    Unknown,
}

/// Whether entering `member` may leave states in the map that this module has no entry for: it
/// hands out the map, or is one of the methods that write it. How the call ends does not matter,
/// since a call Decaf refuses is one the game runs.
pub(super) fn exposes(member: &MethodRef) -> bool {
    match member.owner.as_str() {
        POI_TYPES => matches!(
            member.name.as_str(),
            "TYPE_BY_STATE" | REGISTER | "register" | "bootstrap"
        ),
        POI_HELPER => member.name == "register",
        _ => false,
    }
}

/// The two calls [`State::poi_register`] may answer. Their note at the route's entry waits for
/// that (`State::enter_boxed_route`, `State::boxed_answer`).
pub(super) fn registers(member: &MethodRef) -> bool {
    member.name == "register"
        && match member.owner.as_str() {
            POI_TYPES => member.descriptor == TYPE_REGISTER_DESC,
            POI_HELPER => member.descriptor == HELPER_REGISTER_DESC,
            _ => false,
        }
}

/// Every supervised thread may say so, not only the dispatch thread. Outside a session there is
/// nothing to mark.
fn expose(replaced: bool) {
    let _ = access_context(|state| {
        state.backend.poi_map_exposed = true;
        state.backend.poi_map_replaced |= replaced;
        Ok(())
    });
}

/// `Bridge.exposePoiMap(replaced)`.
pub(super) extern "system" fn expose_map<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
    replaced: jboolean,
) {
    worker_boundary(&mut env, (), |_| expose(replaced != 0));
}

/// `Bridge.poiMapSession()`. Session ids start at one.
pub(super) extern "system" fn map_session<'l>(mut env: JNIEnv<'l>, _class: JClass<'l>) -> jlong {
    worker_boundary(&mut env, 0, |_| {
        access_context(|state| Ok(state.session_id as jlong)).unwrap_or(0)
    })
}

/// `Bridge.readPoiMap()`: the session of a read of `TYPE_BY_STATE` that needs no count of its own
/// ([`State::poi_map_read`]), or zero.
pub(super) extern "system" fn read_map<'l>(mut env: JNIEnv<'l>, _class: JClass<'l>) -> jlong {
    worker_boundary(&mut env, 0, |_| {
        access_context(|state| Ok(state.poi_map_read())).unwrap_or(0)
    })
}

/// `Bridge.recordPoiPut(session, state, holder, previous)`.
pub(super) extern "system" fn record_put<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
    session: jlong,
    state: JObject<'l>,
    holder: JObject<'l>,
    previous: JObjectArray<'l>,
) -> jint {
    worker_boundary(&mut env, PUT_REFUSED, |env| {
        let put = retrying(env, |s, env| {
            s.record_poi_put(env, session as u64, &state, &holder)
        });
        match put {
            Ok(None) => PUT_REFUSED,
            Ok(Some(Previous::Unknown)) => PUT_UNKNOWN,
            Ok(Some(Previous::Known(None))) => PUT_KNOWN,
            Ok(Some(Previous::Known(Some(was)))) => {
                // The write stands. A failure here leaves Java's own exception pending.
                match env.set_object_array_element(&previous, 0, was.as_obj()) {
                    Ok(()) => PUT_KNOWN,
                    Err(fail) => {
                        native_failure(env, fail.into(), |_| "recordPoiPut".into());
                        PUT_REFUSED
                    }
                }
            }
            Err(fail) => {
                // Refused before the write, where the game would have made it.
                expose(false);
                native_failure(env, fail, |_| format!("{POI_TYPES}#TYPE_BY_STATE.put"));
                PUT_REFUSED
            }
        }
    })
}

/// `Bridge.poiExtended(type)`.
pub(super) extern "system" fn extended<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
    object: JObject<'l>,
) -> jboolean {
    worker_boundary(&mut env, 0, |env| {
        match retrying(env, |state, env| state.poi_extended(env, &object)) {
            Ok(extended) => jboolean::from(extended),
            Err(fail) => {
                native_failure(env, fail, |_| format!("{OWNER} as PoiTypeExtension"));
                0
            }
        }
    })
}

/// `Bridge.recordPoiTag(type, tag)`: `wover_setTag`. False when it is not modelled for these
/// operands, with nothing counted.
pub(super) extern "system" fn record_tag<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
    object: JObject<'l>,
    tag: JObject<'l>,
) -> jboolean {
    worker_boundary(&mut env, 0, |env| {
        match retrying(env, |state, env| state.record_poi_tag(env, &object, &tag)) {
            Ok(recorded) => jboolean::from(recorded),
            Err(fail) => {
                native_failure(env, fail, |_| format!("{OWNER}#wover_setTag"));
                0
            }
        }
    })
}

/// `Bridge.recordPoiStates(holder, states)`: the body of `PoiTypes.registerBlockStates`. False
/// when it is not modelled for these operands, with nothing written; the caller counts it then.
pub(super) extern "system" fn record_states<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
    holder: JObject<'l>,
    states: JObject<'l>,
) -> jboolean {
    worker_boundary(&mut env, 0, |env| match register(env, &holder, &states) {
        Ok(recorded) => jboolean::from(recorded),
        Err(fail) => {
            native_failure(env, fail, |_| {
                format!("{POI_TYPES}#{REGISTER}{REGISTER_DESC}")
            });
            0
        }
    })
}

fn register<'l>(
    env: &mut JNIEnv<'l>,
    holder: &JObject<'l>,
    states: &JObject<'l>,
) -> Result<bool, Fail> {
    let recorded = retrying(env, |state, env| {
        state.record_poi_states(env, holder, states)
    });
    let duplicate = match recorded {
        Ok(Recorded::Unknown) => return Ok(false),
        Ok(Recorded::All) => return Ok(true),
        Ok(Recorded::Duplicate(state)) => state,
        Err(fail) => {
            // Refused before any write, where the game would have gone on.
            expose(false);
            return Err(fail);
        }
    };
    // The writes stand whatever the text needs. `%s` prints the state by its own toString, which
    // runs with the state released: a mod's block may override Block.toString.
    let before = item_values::counted_total(env)?;
    let text: JString = env
        .call_method(duplicate.as_obj(), "toString", "()Ljava/lang/String;", &[])?
        .l()?
        .into();
    uncounted(env, before)?;
    if text.is_null() {
        return Err(Fail::Refuse("a block state's text is null".into()));
    }
    let text = string_value(env, &text)?;
    Err(Fail::Throw {
        class: "java/lang/IllegalStateException".into(),
        message: Some(format!("{text} is defined in more than one PoI type")),
    })
}

pub(crate) enum Call<'l> {
    /// The canonical constructor on verified operands.
    Init {
        receiver: JObject<'l>,
        id: i64,
        session: u64,
        states: JObject<'l>,
        numbers: [i32; 2],
        /// No number answered so far in the session came from a counted call.
        known: bool,
    },
    /// `is(state)`: `matchingStates.contains(state)`.
    Contains {
        states: JObject<'l>,
        state: JObject<'l>,
    },
    /// `PoiTypes.getBlockStates(block)`, by the verified definition of `block`.
    BlockStates { definition: Value },
    /// `PoiTypes.forState(state)` of an entry: `Optional.ofNullable(TYPE_BY_STATE.get(state))`.
    ForState { holder: JObject<'l> },
    /// `PoiTypes.hasPoi(state)` of an entry.
    HasPoi,
    /// `PoiTypes.register`, or `PoiHelper.register` of blocks.
    Register(Registration<'l>),
}

/// The operands that name the entry and its states, as the call gave them.
enum Named<'l> {
    /// `PoiTypes.register(registry, key, states, ..)`.
    Key {
        registry: JObject<'l>,
        key: JObject<'l>,
        states: JObject<'l>,
    },
    /// `PoiHelper.register(id, .., blocks)`: the verified definition of each block, in order.
    Id {
        id: JObject<'l>,
        definitions: Vec<Value>,
    },
}

/// One call of [`registers`] whose operands passed [`State::poi_register`]. Nothing is written yet.
pub(crate) struct Registration<'l> {
    member: MethodRef,
    session: u64,
    named: Named<'l>,
    /// `maxTickets` and `validRange`.
    numbers: [i32; 2],
}

impl<'l> Registration<'l> {
    fn run(self, env: &mut JNIEnv<'l>) -> Result<JObject<'l>, Fail> {
        let made = self.registered(env).inspect_err(|_| {
            // The game may have gone on to write the states.
            expose(false);
        })?;
        let Some((made, holder, states)) = made else {
            return self.counted(env);
        };
        // The type is in the registry here, whatever the states do next.
        retrying(env, |state, _| {
            state.backend.host().note_poi_type_undelivered();
            Ok(())
        })
        .inspect_err(|_| expose(false))?;
        // A duplicate state throws from here, with the type registered and the states up to it
        // written, as in the game.
        if register(env, &holder, &states)? {
            Ok(made)
        } else {
            self.counted(env)
        }
    }

    /// The steps before the states: the type, its registry's own holder and the states. `None`
    /// once one of them was counted: what it answered is not the game's.
    #[allow(clippy::type_complexity)]
    fn registered(
        &self,
        env: &mut JNIEnv<'l>,
    ) -> Result<Option<(JObject<'l>, JObject<'l>, JObject<'l>)>, Fail> {
        let before = item_values::counted_total(env)?;
        let (registry, key, states) = match &self.named {
            Named::Key {
                registry,
                key,
                states,
            } => (
                env.new_local_ref(registry)?,
                env.new_local_ref(key)?,
                env.new_local_ref(states)?,
            ),
            Named::Id { id, definitions } => {
                let states = block_set(env, definitions)?;
                let registry = env
                    .call_static_method(
                        "net/minecraft/core/registries/BuiltInRegistries",
                        "$decaf$get$POINT_OF_INTEREST_TYPE",
                        "()Lnet/minecraft/core/Registry;",
                        &[],
                    )?
                    .l()?;
                let root = env
                    .call_static_method(
                        "net/minecraft/core/registries/Registries",
                        "$decaf$get$POINT_OF_INTEREST_TYPE",
                        "()Lnet/minecraft/resources/ResourceKey;",
                        &[],
                    )?
                    .l()?;
                let key = env
                    .call_static_method(
                        "net/minecraft/resources/ResourceKey",
                        "create",
                        hotspot_api::RESOURCE_KEY_CREATE,
                        &[JValue::Object(&root), JValue::Object(id)],
                    )?
                    .l()?;
                (registry, key, states)
            }
        };
        if item_values::counted_total(env)? != before {
            return Ok(None);
        }
        let made = env.new_object(
            OWNER,
            CTOR,
            &[
                JValue::Object(&states),
                JValue::Int(self.numbers[0]),
                JValue::Int(self.numbers[1]),
            ],
        )?;
        if item_values::counted_total(env)? != before {
            return Ok(None);
        }
        // The steps above ran with the state released. The entry belongs to the session whose
        // table was checked.
        retrying(env, |state, _| {
            if state.session_id != self.session {
                return Err(Fail::Refuse("stale point of interest registration".into()));
            }
            Ok(())
        })?;
        env.call_static_method(
            "net/minecraft/core/Registry",
            "register",
            "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/ResourceKey;Ljava/lang/Object;)Ljava/lang/Object;",
            &[
                JValue::Object(&registry),
                JValue::Object(&key),
                JValue::Object(&made),
            ],
        )?;
        if item_values::counted_total(env)? != before {
            return Ok(None);
        }
        let holder = env
            .call_method(
                &registry,
                "getOrThrow",
                GET_OR_THROW,
                &[JValue::Object(&key)],
            )?
            .l()?;
        if item_values::counted_total(env)? != before {
            return Ok(None);
        }
        Ok(Some((made, holder, states)))
    }

    /// The answer of any counted call: its count, and a placeholder that refuses every use.
    fn counted(&self, env: &mut JNIEnv<'l>) -> Result<JObject<'l>, Fail> {
        expose(false);
        retrying(env, |state, _| {
            state
                .backend
                .session()
                .enter()
                .record_unknown_host_call(&self.member)
                .map_err(native_fail)
        })?;
        retrying(env, |state, env| {
            state.encode_value(env, placeholder_value(&self.member), TYPE_DESC)
        })
    }
}

/// The definition's own, complete list of states. Only it is read under the lock.
fn listed_states<'l>(env: &mut JNIEnv<'l>, definition: &Value) -> Result<JObject<'l>, Fail> {
    retrying(env, |state, env| {
        let object = state.encode_value(env, definition.clone(), &format!("L{DEFINITION};"))?;
        state.possible_states(env, definition, &object)
    })
}

/// `PoiHelper`'s set: `ImmutableSet.builder()`, `addAll` of each block's states, `build()`.
fn block_set<'l>(env: &mut JNIEnv<'l>, definitions: &[Value]) -> Result<JObject<'l>, Fail> {
    let builder = env
        .call_static_method(
            "com/google/common/collect/ImmutableSet",
            "builder",
            "()Lcom/google/common/collect/ImmutableSet$Builder;",
            &[],
        )?
        .l()?;
    for definition in definitions {
        let states = listed_states(env, definition)?;
        let same = env
            .call_method(
                &builder,
                "addAll",
                "(Ljava/lang/Iterable;)Lcom/google/common/collect/ImmutableSet$Builder;",
                &[JValue::Object(&states)],
            )?
            .l()?;
        env.delete_local_ref(same)?;
        env.delete_local_ref(states)?;
    }
    Ok(env
        .call_method(
            &builder,
            "build",
            "()Lcom/google/common/collect/ImmutableSet;",
            &[],
        )?
        .l()?)
}

/// Refuse an answer built from a call that was counted while it ran.
fn uncounted(env: &mut JNIEnv, before: usize) -> Result<(), Fail> {
    if item_values::counted_total(env)? != before {
        return Err(Fail::Refuse(
            "a point of interest type read a counted call".into(),
        ));
    }
    Ok(())
}

impl<'l> Call<'l> {
    /// With the state released: every arm calls back into the bridge for each state.
    pub(super) fn run(self, env: &mut JNIEnv<'l>) -> Result<JObject<'l>, Fail> {
        let before = item_values::counted_total(env)?;
        match self {
            Self::Init {
                receiver,
                id,
                session,
                states,
                numbers,
                known,
            } => {
                let copy = env
                    .call_static_method(
                        "java/util/Set",
                        "copyOf",
                        "(Ljava/util/Collection;)Ljava/util/Set;",
                        &[JValue::Object(&states)],
                    )?
                    .l()?;
                uncounted(env, before)?;
                retrying(env, |state, env| {
                    if state.session_id != session
                        || !state.handles.java_origin(id)
                        || state.handles.record(id) != 0
                    {
                        return Err(Fail::Refuse("stale point of interest type".into()));
                    }
                    let values = [
                        JValue::Object(&copy),
                        JValue::Int(numbers[0]),
                        JValue::Int(numbers[1]),
                    ];
                    for ((field, ty), value) in FIELDS.into_iter().zip(values) {
                        env.set_field(&receiver, field, ty, value)?;
                    }
                    state.handles.mark_record(id, KIND_POI_TYPE);
                    if known {
                        state.handles.mark_known_numbers(id);
                    }
                    Ok(JObject::null())
                })
            }
            Self::Contains { states, state } => {
                let hit = env
                    .call_method(
                        &states,
                        "contains",
                        "(Ljava/lang/Object;)Z",
                        &[JValue::Object(&state)],
                    )?
                    .z()?;
                uncounted(env, before)?;
                Ok(env
                    .call_static_method(
                        "java/lang/Boolean",
                        "valueOf",
                        "(Z)Ljava/lang/Boolean;",
                        &[JValue::Bool(hit.into())],
                    )?
                    .l()?)
            }
            Self::BlockStates { definition } => {
                // The copy below hashes, and may compare, each state.
                let states = listed_states(env, &definition)?;
                let copy = env
                    .call_static_method(
                        "com/google/common/collect/ImmutableSet",
                        "copyOf",
                        "(Ljava/util/Collection;)Lcom/google/common/collect/ImmutableSet;",
                        &[JValue::Object(&states)],
                    )?
                    .l()?;
                uncounted(env, before)?;
                Ok(copy)
            }
            Self::Register(call) => call.run(env),
            Self::ForState { holder } => Ok(env
                .call_static_method(
                    "java/util/Optional",
                    "ofNullable",
                    "(Ljava/lang/Object;)Ljava/util/Optional;",
                    &[JValue::Object(&holder)],
                )?
                .l()?),
            Self::HasPoi => Ok(env
                .call_static_method(
                    "java/lang/Boolean",
                    "valueOf",
                    "(Z)Ljava/lang/Boolean;",
                    &[JValue::Bool(1)],
                )?
                .l()?),
        }
    }
}

impl State {
    /// The pinned shim class, checked once per session (`Carriers.isPoiTypeSurface`).
    fn poi_type_surface(&mut self, env: &mut JNIEnv) -> Result<bool, Fail> {
        if let Some(known) = self.item_values.poi_surface {
            return Ok(known);
        }
        let known = env
            .call_static_method("decaf/rt/Carriers", "isPoiTypeSurface", "()Z", &[])?
            .z()?;
        self.item_values.poi_surface = Some(known);
        Ok(known)
    }

    /// Whether `object` has WorldWeaver's interface in the game. Only a type whose constructor was
    /// answered, or one the game registered: every `PoiType` has it, but no other object is known to
    /// be one.
    fn poi_extended(&mut self, env: &mut JNIEnv, object: &JObject) -> Result<bool, Fail> {
        if object.is_null()
            || self.backend.host_only
            || !self.facts.pinned_fabric_surface()
            || !self.routes.uses_facts(&self.facts)
            || !self.poi_type_surface(env)?
            || !self.is_instance_of(env, object, OWNER)?
            || !self.backend.host().jvm_poi_extension_exact()
        {
            return Ok(false);
        }
        let value = self.decode_value(env, object, TYPE_DESC)?;
        if matches!(&value, Value::Host(handle) if handle.is_vanilla_poi_type()) {
            return Ok(true);
        }
        Ok(java_allocated(&value)
            && self.handles.id(&value).is_some_and(|id| {
                self.handles.java_origin(id) && self.handles.record(id) == KIND_POI_TYPE
            }))
    }

    /// The Mixin's `wover_setTag` is one field store, so a null tag is as good as another.
    /// The count comes last, so a retry finds nothing half done.
    fn record_poi_tag(
        &mut self,
        env: &mut JNIEnv,
        object: &JObject,
        tag: &JObject,
    ) -> Result<bool, Fail> {
        if !self.poi_extended(env, object)? {
            return Ok(false);
        }
        if !tag.is_null() {
            if !self.is_instance_of(env, tag, TAG_KEY)? {
                return Ok(false);
            }
            let value = self.decode_value(env, tag, TAG_KEY_DESC)?;
            if placeholder_call(&value).is_some() {
                return Ok(false);
            }
        }
        self.backend.host_calls += 1;
        self.backend.host().note_poi_tag_undelivered();
        Ok(true)
    }

    fn verified_state(&mut self, env: &mut JNIEnv, object: &JObject) -> Result<bool, Fail> {
        if object.is_null() || !self.is_instance_of(env, object, STATE)? {
            return Ok(false);
        }
        let value = self.decode_value(env, object, STATE_DESC)?;
        Ok(self.backend.host().jvm_verified_state(&value))
    }

    /// The class of `set` and its elements in iteration order, when it is one of [`COPIED`] and
    /// holds only verified states. Each of those classes fills `toArray` in the order its
    /// iterator, and so `forEach`, walks.
    fn verified_elements<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        set: &JObject<'l>,
    ) -> Result<Option<(String, JObjectArray<'l>)>, Fail> {
        if set.is_null() {
            return Ok(None);
        }
        let class = env.get_object_class(set)?;
        let name: JString = env
            .call_method(&class, "getName", "()Ljava/lang/String;", &[])?
            .l()?
            .into();
        let name = string_value(env, &name)?.replace('.', "/");
        if !COPIED.contains(&name.as_str()) {
            return Ok(None);
        }
        // A mod may carry its own class under Guava's name.
        let parent = env.find_class(&name)?;
        if !env.is_same_object(&class, &parent)? {
            return Ok(None);
        }
        let states: JObjectArray = env
            .call_method(set, "toArray", "()[Ljava/lang/Object;", &[])?
            .l()?
            .into();
        for i in 0..env.get_array_length(&states)? {
            let state = env.get_object_array_element(&states, i)?;
            let verified = self.verified_state(env, &state)?;
            env.delete_local_ref(state)?;
            if !verified {
                return Ok(None);
            }
        }
        Ok(Some((name, states)))
    }

    /// Keep the precise snapshot whose elements we checked. The call to Set.copyOf
    /// runs outside the bridge lock. Passing the original mutable set there would
    /// let a concurrent insertion reach hashing without verification. JDK 25
    /// returns its own immutable sets unchanged, so preserve their identity.
    fn verified_states<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        set: JObject<'l>,
    ) -> Result<Option<JObject<'l>>, Fail> {
        let Some((name, states)) = self.verified_elements(env, &set)? else {
            return Ok(None);
        };
        if matches!(
            name.as_str(),
            "java/util/ImmutableCollections$Set12" | "java/util/ImmutableCollections$SetN"
        ) {
            return Ok(Some(set));
        }
        let snapshot = env
            .call_static_method(
                "java/util/Arrays",
                "asList",
                "([Ljava/lang/Object;)Ljava/util/List;",
                &[JValue::Object(&states)],
            )?
            .l()?;
        Ok(Some(snapshot))
    }

    /// The session whose map a class tweaker's read of `TYPE_BY_STATE` hands out without a count,
    /// or zero. The read has no effect and one answer: the reference of the one map, which is
    /// never null. What the reference is used for is answered, or refused and counted, there
    /// (`PoiMapWrites`, [`Self::count_poi_map_use`]).
    ///
    /// That holds while a put can be kept at all ([`Self::poi_map_holder`]'s gates) and no mod
    /// stored the field. Outside the window of the entrypoints before the freeze the read may be
    /// the one that initializes `PoiTypes`, so it counts.
    fn poi_map_read(&mut self) -> jlong {
        if self.backend.host_only
            || self.backend.poi_map_replaced
            || !self.entity_types_open()
            || !self.facts.pinned_fabric_surface()
            || !self.routes.uses_facts(&self.facts)
            || !self.backend.host().jvm_poi_writes_exact()
        {
            return 0;
        }
        self.backend.host_calls += 1;
        self.session_id as jlong
    }

    /// A native got `object`, whose placeholder key is `key`. If it is the map of a read nothing
    /// counted, that read counts now: its contents were asked for.
    pub(super) fn count_poi_map_use(
        &mut self,
        env: &mut JNIEnv,
        object: &JObject,
        key: &str,
    ) -> Result<(), Fail> {
        if key != MAP_KEY || !self.is_instance_of(env, object, MAP_WRITES)? {
            return Ok(());
        }
        let first = env.call_method(object, "used", "()Z", &[])?.z()?;
        if !first {
            return Ok(());
        }
        self.backend
            .session()
            .enter()
            .record_unknown_host_call(&MethodRef {
                owner: POI_TYPES.into(),
                name: "TYPE_BY_STATE".into(),
                descriptor: ":Ljava/util/Map;".into(),
            })
            .map_err(native_fail)
    }

    /// A counted call made at a mod's own site never enters a route, so its effect on the map is
    /// noted here. A read of the field is not one: `PoiMapWrites` follows what the mod does with it.
    pub(crate) fn note_counted_poi_write(&mut self, member: &MethodRef) {
        if member.name != "TYPE_BY_STATE" {
            self.backend.note_poi_map_exposed(member);
        }
        self.backend.note_holder_rebinding(member, true);
    }

    /// `holder` as an entry keeps it, when a write to the game's map can be kept at all. The game
    /// only stores the holder, so any real one will do, but a counted call's placeholder is not the
    /// object the game would store.
    fn poi_map_holder(
        &mut self,
        env: &mut JNIEnv,
        holder: &JObject,
    ) -> Result<Option<GlobalRef>, Fail> {
        if holder.is_null()
            || self.backend.host_only
            || !self.facts.pinned_fabric_surface()
            || !self.routes.uses_facts(&self.facts)
            || !self.is_instance_of(env, holder, HOLDER)?
            || !self.backend.host().jvm_poi_writes_exact()
        {
            return Ok(None);
        }
        let value = self.decode_value(env, holder, HOLDER_DESC)?;
        if placeholder_call(&value).is_some() {
            return Ok(None);
        }
        Ok(Some(env.new_global_ref(holder)?))
    }

    /// `TYPE_BY_STATE.put(state, holder)` on the map `session` read. `None`: not modelled, and
    /// nothing was written. Everything that can fail comes before the write.
    fn record_poi_put(
        &mut self,
        env: &mut JNIEnv,
        session: u64,
        state: &JObject,
        holder: &JObject,
    ) -> Result<Option<Previous>, Fail> {
        if self.session_id != session || self.backend.poi_map_replaced {
            return Ok(None);
        }
        let Some(holder) = self.poi_map_holder(env, holder)? else {
            return Ok(None);
        };
        if !self.verified_state(env, state)? {
            return Ok(None);
        }
        let value = self.decode_value(env, state, STATE_DESC)?;
        let Some(id) = self.handles.id(&value) else {
            return Ok(None);
        };
        if let Some(entry) = self.item_values.poi_map.get(&id)
            && !env.is_same_object(entry.state.as_obj(), state)?
        {
            return Ok(None);
        }
        let state = env.new_global_ref(state)?;
        self.backend.host_calls += 1;
        self.backend.host().note_poi_states_undelivered();
        let was = self.item_values.poi_map.insert(id, Entry { state, holder });
        Ok(Some(if self.backend.poi_map_exposed {
            Previous::Unknown
        } else {
            Previous::Known(was.map(|entry| entry.holder))
        }))
    }

    /// The writes of `registerBlockStates(holder, states)`, all or none of them unless a state is
    /// a duplicate. Everything that can fail comes first, so a retry finds nothing half done.
    fn record_poi_states<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        holder: &JObject<'l>,
        states: &JObject<'l>,
    ) -> Result<Recorded, Fail> {
        if self.backend.poi_map_exposed {
            return Ok(Recorded::Unknown);
        }
        let Some(holder) = self.poi_map_holder(env, holder)? else {
            return Ok(Recorded::Unknown);
        };
        let Some((_, elements)) = self.verified_elements(env, states)? else {
            return Ok(Recorded::Unknown);
        };
        let mut writes = Vec::new();
        let mut duplicate = None;
        for i in 0..env.get_array_length(&elements)? {
            let object = env.get_object_array_element(&elements, i)?;
            let value = self.decode_value(env, &object, STATE_DESC)?;
            let Some(id) = self.handles.id(&value) else {
                return Ok(Recorded::Unknown);
            };
            let state = env.new_global_ref(&object)?;
            if let Some(entry) = self.item_values.poi_map.get(&id) {
                if !env.is_same_object(entry.state.as_obj(), &object)? {
                    return Ok(Recorded::Unknown);
                }
                duplicate = Some(state.clone());
            }
            env.delete_local_ref(object)?;
            writes.push((
                id,
                Entry {
                    state,
                    holder: holder.clone(),
                },
            ));
            if duplicate.is_some() {
                break;
            }
        }
        // It returns the exception it is given, which the lambda throws.
        if duplicate.is_some()
            && !self.backend.host().game_method_exact(
                UTIL,
                "pauseInIde",
                "(Ljava/lang/Throwable;)Ljava/lang/Throwable;",
            )
        {
            return Ok(Recorded::Unknown);
        }
        self.backend
            .note_hooked_members(&[(POI_TYPES, REGISTER, REGISTER_DESC)]);
        self.backend.host_calls += 1;
        if !writes.is_empty() {
            self.backend.host().note_poi_states_undelivered();
        }
        self.item_values.poi_map.extend(writes);
        Ok(duplicate.map_or(Recorded::All, Recorded::Duplicate))
    }

    /// `PoiTypes.register`, or `PoiHelper.register` of blocks ([`registers`]), when every step of
    /// it can be answered. `None` keeps the counted call. Nothing is written here.
    ///
    /// It is not answered once the map may hold unseen states, for its last step acts on the holder
    /// it finds.
    pub(super) fn poi_register<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        route: &Route,
        objects: Option<&JObjectArray>,
        args: &[Value],
    ) -> Result<Option<Produced<'l>>, Fail> {
        let r = &route.member;
        if route.kind != RouteKind::Static
            || !registers(r)
            || !self.entity_types_open()
            || self.backend.host_only
            || self.backend.poi_map_exposed
            || !self.facts.pinned_fabric_surface()
            || !self.routes.uses_facts(&self.facts)
            || !self.poi_type_surface(env)?
        {
            return Ok(None);
        }
        let Some(objects) = objects.filter(|a| !a.is_null()) else {
            return Ok(None);
        };
        if env.get_array_length(objects)? as usize != args.len() {
            return Ok(None);
        }
        // The later steps refuse or count under these too, but only once an earlier one has run.
        let host = self.backend.host();
        if !host.jvm_poi_writes_exact()
            || !host.game_method_exact(OWNER, "<init>", CTOR)
            || !FIELDS
                .iter()
                .all(|&(field, ty)| host.game_final_field_kept(OWNER, field, ty))
            || !host.game_method_exact(HOLDER_GETTER, "getOrThrow", GET_OR_THROW)
        {
            return Ok(None);
        }
        let (named, numbers) = match args {
            [registry, key, _, Value::Int(tickets), Value::Int(range)] => {
                if !self
                    .backend
                    .host()
                    .jvm_poi_registration(Some(registry), key)
                {
                    return Ok(None);
                }
                let states = env.get_object_array_element(objects, 2)?;
                if self.verified_elements(env, &states)?.is_none() {
                    return Ok(None);
                }
                let named = Named::Key {
                    registry: env.get_object_array_element(objects, 0)?,
                    key: env.get_object_array_element(objects, 1)?,
                    states,
                };
                (named, [*tickets, *range])
            }
            [id, Value::Int(tickets), Value::Int(range), _] => {
                let host = self.backend.host();
                if !host.game_method_exact(POI_HELPER, "register", HELPER_REGISTER_DESC)
                    || !host.jvm_poi_registration(None, id)
                {
                    return Ok(None);
                }
                let blocks: JObjectArray = env.get_object_array_element(objects, 3)?.into();
                if blocks.is_null() {
                    return Ok(None);
                }
                // What the helper adds for a block is the list `getBlockStates` copies.
                let listed = MethodRef {
                    owner: POI_TYPES.into(),
                    name: "getBlockStates".into(),
                    descriptor: format!("({BLOCK_DESC}){SET_DESC}"),
                };
                let mut definitions = Vec::new();
                for i in 0..env.get_array_length(&blocks)? {
                    let block = env.get_object_array_element(&blocks, i)?;
                    if block.is_null() {
                        return Ok(None);
                    }
                    let value = self.decode_value(env, &block, BLOCK_DESC)?;
                    env.delete_local_ref(block)?;
                    let Some(definition) =
                        self.backend.host().jvm_poi_block_states(&listed, &[value])
                    else {
                        return Ok(None);
                    };
                    definitions.push(definition);
                }
                let named = Named::Id {
                    id: env.get_object_array_element(objects, 0)?,
                    definitions,
                };
                (named, [*tickets, *range])
            }
            _ => return Ok(None),
        };
        self.backend.host_calls += 1;
        Ok(Some(Produced::PoiType(Call::Register(Registration {
            member: r.clone(),
            session: self.session_id,
            named,
            numbers,
        }))))
    }

    /// `PoiTypes.forState(state)` and `hasPoi(state)` of a state with an entry. `None` keeps the
    /// counted call. That is every miss, and every call while game Mixins are selected or not yet
    /// known: a handler Decaf does not run may have written the map since (wover's world load
    /// rebuilds it), and Lootr's change both answers.
    pub(super) fn poi_state_read<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        route: &Route,
        objects: Option<&JObjectArray>,
        args: &[Value],
    ) -> Result<Option<Produced<'l>>, Fail> {
        let r = &route.member;
        if route.kind != RouteKind::Static || r.owner != POI_TYPES {
            return Ok(None);
        }
        let holder_wanted = match (r.name.as_str(), r.descriptor.as_str()) {
            (
                "forState",
                "(Lnet/minecraft/world/level/block/state/BlockState;)Ljava/util/Optional;",
            ) => true,
            ("hasPoi", "(Lnet/minecraft/world/level/block/state/BlockState;)Z") => false,
            _ => return Ok(None),
        };
        if self.backend.host_only
            || self.backend.poi_map_exposed
            || !self.facts.pinned_fabric_surface()
            || !self.routes.uses_facts(&self.facts)
            || !matches!(
                self.backend.host().game_mixins(),
                horizon_native_java::GameMixins::Absent
            )
        {
            return Ok(None);
        }
        let ([state], Some(objects)) = (args, objects.filter(|a| !a.is_null())) else {
            return Ok(None);
        };
        let Some(entry) = self
            .handles
            .id(state)
            .and_then(|id| self.item_values.poi_map.get(&id))
        else {
            return Ok(None);
        };
        let object = env.get_object_array_element(objects, 0)?;
        if !env.is_same_object(entry.state.as_obj(), &object)? {
            return Ok(None);
        }
        let call = if holder_wanted {
            Call::ForState {
                holder: env.new_local_ref(entry.holder.as_obj())?,
            }
        } else {
            Call::HasPoi
        };
        self.backend.host_calls += 1;
        Ok(Some(Produced::PoiType(call)))
    }

    /// `PoiTypes.getBlockStates(block)` for a verified block, with the gates of
    /// [`Self::possible_states_call`]. `None` keeps the ordinary counted path.
    pub(super) fn poi_block_states<'l>(
        &mut self,
        route: &Route,
        args: &[Value],
    ) -> Option<Produced<'l>> {
        if route.kind != RouteKind::Static
            || route.member.name != "getBlockStates"
            || self.backend.host_only
            || !self.facts.pinned_fabric_surface()
            || !self.routes.uses_facts(&self.facts)
        {
            return None;
        }
        let definition = self
            .backend
            .host()
            .jvm_poi_block_states(&route.member, args)?;
        self.backend.host_calls += 1;
        Some(Produced::PoiType(Call::BlockStates { definition }))
    }

    /// Answers a mod's own `PoiType`. `None` leaves the call to the host, which counts it.
    pub(super) fn poi_type_answer<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        route: &Route,
        receiver: Option<&Value>,
        recv: &JObject,
        args: Option<&JObjectArray>,
    ) -> Result<Option<Produced<'l>>, Fail> {
        let r = &route.member;
        if r.owner != OWNER || route.kind != RouteKind::Virtual {
            return Ok(None);
        }
        let Some(receiver) = receiver else {
            return Ok(None);
        };
        if self.backend.host_only
            || !java_allocated(receiver)
            || !self.facts.pinned_fabric_surface()
            || !self.routes.uses_facts(&self.facts)
            || !self.poi_type_surface(env)?
            || !self.is_instance_of(env, recv, OWNER)?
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
        let name = r.name.as_str();
        let desc = r.descriptor.as_str();
        // A selected game Mixin that may change this body leaves the call to the host.
        if !self.backend.host().game_method_exact(OWNER, name, desc) {
            return Ok(None);
        }
        let args = args.filter(|a| !a.is_null());
        let arity = args.map_or(Ok(0), |a| env.get_array_length(a))? as usize;
        let made = self.handles.record(id);
        if route.is_constructor {
            if made != 0 || desc != CTOR || arity != FIELDS.len() {
                return Ok(None);
            }
            // A Mixin that may store a field later would leave the reads below wrong.
            let host = self.backend.host();
            if !FIELDS
                .iter()
                .all(|&(field, ty)| host.game_final_field_kept(OWNER, field, ty))
            {
                return Ok(None);
            }
            let known = !host.is_counted_numeric_answered();
            let args = args.unwrap();
            let states = env.get_object_array_element(args, 0)?;
            let Some(states) = self.verified_states(env, states)? else {
                return Ok(None);
            };
            let numbers = [
                self.record_operand(env, args, 1, "I")?.i()?,
                self.record_operand(env, args, 2, "I")?.i()?,
            ];
            let receiver = env.new_local_ref(recv)?;
            self.backend.host_calls += 1;
            return Ok(Some(Produced::PoiType(Call::Init {
                receiver,
                id,
                session: self.session_id,
                states,
                numbers,
                known,
            })));
        }
        if made != KIND_POI_TYPE {
            return Ok(None);
        }
        let answer = match (name, desc, arity) {
            ("matchingStates", "()Ljava/util/Set;", 0) => {
                item_values::read_field(env, recv, "matchingStates", SET_DESC, route)?
            }
            // A stored number may be a counted call's 0: its read stays counted.
            ("maxTickets" | "validRange", "()I", 0) if self.handles.known_numbers(id) => {
                item_values::read_field(env, recv, name, "I", route)?
            }
            ("is", "(Lnet/minecraft/world/level/block/state/BlockState;)Z", 1) => {
                let state = env.get_object_array_element(args.unwrap(), 0)?;
                if !self.verified_state(env, &state)? {
                    return Ok(None);
                }
                let states = env.get_field(recv, "matchingStates", SET_DESC)?.l()?;
                Produced::PoiType(Call::Contains { states, state })
            }
            _ => return Ok(None),
        };
        self.backend.host_calls += 1;
        Ok(Some(answer))
    }
}

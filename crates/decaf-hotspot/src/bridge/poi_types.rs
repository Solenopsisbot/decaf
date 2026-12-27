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
//! This says nothing about a registry or a world. `PoiTypes.registerBlockStates`, the
//! state-to-type map behind it (`TYPE_BY_STATE`), the vanilla types, `NONE`, and this record's
//! `equals`, `hashCode` and `toString` stay with the host, which counts them.
use super::*;
use hotspot_api::blocks::{DEFINITION, STATE};

const OWNER: &str = "net/minecraft/world/entity/ai/village/poi/PoiType";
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
                // The list is the definition's own, complete one. Only it is read under the
                // lock: the copy below hashes, and may compare, each state.
                let states = retrying(env, |state, env| {
                    let object =
                        state.encode_value(env, definition.clone(), &format!("L{DEFINITION};"))?;
                    state.possible_states(env, &definition, &object)
                })?;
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

    fn verified_state(&mut self, env: &mut JNIEnv, object: &JObject) -> Result<bool, Fail> {
        if object.is_null() || !self.is_instance_of(env, object, STATE)? {
            return Ok(false);
        }
        let value = self.decode_value(env, object, STATE_DESC)?;
        Ok(self.backend.host().jvm_verified_state(&value))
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
        if set.is_null() {
            return Ok(None);
        }
        let class = env.get_object_class(&set)?;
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
            .call_method(&set, "toArray", "()[Ljava/lang/Object;", &[])?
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

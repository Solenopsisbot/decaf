//! `BuiltInRegistries.acquireBootstrapRegistrationLookup(registry)` before the delayed freeze.
//!
//! 26.3 bytecode (javap):
//!
//! * The factory is `((WritableRegistry) registry).createRegistrationLookup()`. For a
//!   `MappedRegistry` that is `validateWrite()`, which throws once the registry is frozen, and then
//!   `new MappedRegistry$1(this)`: another object for each call. `DefaultedMappedRegistry` inherits
//!   both.
//! * `MappedRegistry$1` has one field, its registry, and `Object`'s own `equals`, `hashCode` and
//!   `toString`.
//! * Its `getOrThrow(TagKey)` is `frozenTags.computeIfAbsent(tag, this::createTag)`. It returns a
//!   `HolderSet.Named` for every tag and throws for none, whether the registry is frozen or not.
//!   A set made here is unbound: `isBound()` is false and `contents()` throws. The freeze binds it
//!   to nothing, and the data pack later binds it to its members.
//!
//! So the lookup is answered with the real class while `State::entity_types_open` holds, the window
//! in which Fabric's registry sync keeps these registries open. The tag set is not answered. The
//! call is counted, and its result is the counted placeholder (#705), which refuses every use:
//! nothing here says that a tag is bound, unbound, empty, or has a member. What the proof above
//! allows is only that the call returned an object, so that code which stores the set can go on.
//!
//! The lookup's other members are counted and refused outright. The `ResourceKey` ones throw for an
//! absent entry of `BLOCK` or `ITEM`, so no result may be claimed for them. After the freeze,
//! outside those entrypoints, for any other registry, or under a Mixin in one of the bodies above,
//! the factory itself stays with the host, which counts it.
use super::*;

const REGISTRIES: &str = "net/minecraft/core/registries/BuiltInRegistries";
const ACQUIRE: &str = "acquireBootstrapRegistrationLookup";
const ACQUIRE_DESC: &str = "(Lnet/minecraft/core/Registry;)Lnet/minecraft/core/HolderGetter;";
const REGISTRY: &str = "net/minecraft/core/MappedRegistry";
const REGISTRY_DESC: &str = "Lnet/minecraft/core/MappedRegistry;";
const DEFAULTED: &str = "net/minecraft/core/DefaultedMappedRegistry";
const LOOKUP: &str = "net/minecraft/core/MappedRegistry$1";
const CTOR: &str = "(Lnet/minecraft/core/MappedRegistry;)V";
/// The interface, whose `getRandomElementOf` the lookup inherits.
const GETTER: &str = "net/minecraft/core/HolderGetter";
const TAG_SET_DESC: &str = "(Lnet/minecraft/tags/TagKey;)Lnet/minecraft/core/HolderSet$Named;";
/// `Handles::record`: [`CTOR`] stored a verified registry in this handle generation.
const KIND_LOOKUP: u8 = 38;

/// The factory on a verified registry.
pub(crate) struct Call<'l> {
    registry: JObject<'l>,
}

impl<'l> Call<'l> {
    /// The constructor runs through its own route, which [`State::registration_lookup_answer`]
    /// answers in turn.
    pub(super) fn run(self, env: &mut JNIEnv<'l>) -> Result<JObject<'l>, Fail> {
        let before = item_values::counted_total(env)?;
        let lookup = env.new_object(LOOKUP, CTOR, &[JValue::Object(&self.registry)])?;
        if item_values::counted_total(env)? != before {
            return Err(Fail::Refuse(
                "a registration lookup's constructor was counted".into(),
            ));
        }
        Ok(lookup)
    }
}

impl State {
    /// The pinned shim classes, checked once per session
    /// (`Carriers.isRegistrationLookupSurface`).
    fn lookup_surface(&mut self, env: &mut JNIEnv) -> Result<bool, Fail> {
        if let Some(known) = self.item_values.lookup_surface {
            return Ok(known);
        }
        let known = env
            .call_static_method(
                "decaf/rt/Carriers",
                "isRegistrationLookupSurface",
                "()Z",
                &[],
            )?
            .z()?;
        self.item_values.lookup_surface = Some(known);
        Ok(known)
    }

    /// Why `registry` is not a built-in registry that still takes entries, of a class whose
    /// `createRegistrationLookup` is known. `None`: it is one.
    fn registry_blocker(
        &mut self,
        env: &mut JNIEnv,
        registry: &JObject,
    ) -> Result<Option<&'static str>, Fail> {
        if registry.is_null() {
            return Ok(Some("a null registry"));
        }
        if !self.entity_types_open() {
            return Ok(Some("outside the window before the delayed freeze"));
        }
        let value = self.decode_value(env, registry, "Ljava/lang/Object;")?;
        if !self.backend.host().registration_lookup_exact(&value) {
            return Ok(Some("the host's registry, freeze or Mixin check"));
        }
        let Value::Host(handle) = &value else {
            return Ok(Some("not a host registry"));
        };
        if !handle.canonical() || !self.backend.host().is_strongly_reachable_handle(handle) {
            return Ok(Some("a registry without a lasting identity"));
        }
        if !matches!(self.exact_shim_class(handle), Some(REGISTRY | DEFAULTED)) {
            return Ok(Some("a registry of an unproven class"));
        }
        if !self.is_instance_of(env, registry, REGISTRY)? {
            return Ok(Some("a Java object that is not a MappedRegistry"));
        }
        Ok(None)
    }

    /// The host counts the factory because of `why`. Said only under the epoch ladder: it changes
    /// no answer.
    fn lookup_declined(why: &str) {
        if crate::runtime::epoch_ladder::on() {
            eprintln!("decaf: {ACQUIRE} declined: {why}");
        }
    }

    /// Answers the factory, and the members of the lookup it made. `None` leaves the call to the
    /// host, which counts it.
    pub(super) fn registration_lookup_answer<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        route: &Route,
        receiver: Option<&Value>,
        recv: &JObject,
        args: Option<&JObjectArray>,
    ) -> Result<Option<Produced<'l>>, Fail> {
        let r = &route.member;
        let (owner, name, desc) = (r.owner.as_str(), r.name.as_str(), r.descriptor.as_str());
        let factory = (owner, name, desc) == (REGISTRIES, ACQUIRE, ACQUIRE_DESC);
        let expected = if factory {
            RouteKind::Static
        } else if matches!(owner, LOOKUP | GETTER) {
            RouteKind::Virtual
        } else {
            return Ok(None);
        };
        let blocker = if route.kind != expected {
            Some("another route kind")
        } else if self.backend.host_only {
            Some("host only")
        } else if !self.facts.pinned_fabric_surface() || !self.routes.uses_facts(&self.facts) {
            Some("facts that are not the pinned ones")
        } else if !self.lookup_surface(env)? {
            Some("a shim class that is not the pinned one")
        } else {
            None
        };
        if let Some(why) = blocker {
            if factory {
                Self::lookup_declined(why);
            }
            return Ok(None);
        }
        let args = args.filter(|a| !a.is_null());
        let arity = args.map_or(Ok(0), |a| env.get_array_length(a))? as usize;
        if factory {
            let Some(args) = args.filter(|_| arity == 1 && recv.is_null()) else {
                Self::lookup_declined("other operands");
                return Ok(None);
            };
            let registry = env.get_object_array_element(args, 0)?;
            if let Some(why) = self.registry_blocker(env, &registry)? {
                Self::lookup_declined(why);
                return Ok(None);
            }
            // The bodies this answer stands for; the factory's own note is made at the entry.
            if !self.backend.answers_for(&[
                (
                    REGISTRY,
                    "createRegistrationLookup",
                    "()Lnet/minecraft/core/HolderGetter;",
                ),
                (REGISTRY, "validateWrite", "()V"),
            ]) {
                Self::lookup_declined("a selected Mixin");
                return Ok(None);
            }
            self.backend.host_calls += 1;
            return Ok(Some(Produced::RegistrationLookup(Call { registry })));
        }
        let Some(receiver) = receiver.filter(|receiver| java_allocated(receiver)) else {
            return Ok(None);
        };
        let Some(id) = self
            .handles
            .id(receiver)
            .filter(|id| self.handles.java_origin(*id))
        else {
            return Ok(None);
        };
        let made = self.handles.record(id);
        if route.is_constructor {
            let Some(args) =
                args.filter(|_| made == 0 && arity == 1 && (owner, desc) == (LOOKUP, CTOR))
            else {
                return Ok(None);
            };
            let registry = env.get_object_array_element(args, 0)?;
            if self.registry_blocker(env, &registry)?.is_some()
                || !self.is_instance_of(env, recv, LOOKUP)?
            {
                return Ok(None);
            }
            env.set_field(recv, "this$0", REGISTRY_DESC, JValue::Object(&registry))?;
            self.handles.mark_record(id, KIND_LOOKUP);
            self.backend.host_calls += 1;
            return Ok(Some(Produced::Value(
                Value::Void,
                Arc::clone(&route.result),
            )));
        }
        if made != KIND_LOOKUP {
            return Ok(None);
        }
        // Counted whatever comes next: no member's answer is known.
        self.backend.host_calls += 1;
        self.backend.record_counted_member(r)?;
        if (owner, name, desc, arity) == (LOOKUP, "getOrThrow", TAG_SET_DESC, 1)
            && self.backend.host().registration_tag_set_exact()
        {
            return Ok(Some(Produced::Value(
                placeholder_value(r),
                Arc::clone(&route.result),
            )));
        }
        Err(Fail::Counted)
    }
}
